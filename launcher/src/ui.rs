use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{
    Align, Color32, ColorImage, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, TextureHandle, TextureOptions, Vec2,
};

use crate::config::{BindContext, LauncherConfig};
use crate::controller::{ControllerLayout, detect_connected_controller};
use crate::embedded::{
    install_fonts, load_bg_frames, load_controller_images, load_criminal_icons, load_github_icon,
    load_logo, load_love_icons, load_palms, load_tommy,
};
use crate::gpu::{GameValidation, GpuVendor, HardwareInfo, validate_game_path};
use crate::icons::{
    TabIcon, paint_floppy_icon, paint_ps_controller_icon, paint_revert_icon, paint_tab_icon,
};
use crate::i18n::{is_rtl, tr};
use crate::runner::{
    ActiveTask, CacheStats, ExternalMod, WorkerState, runtime_exe_path, scan_cache_stats,
    scan_external_mods, spawn_compile_shaders_only, spawn_game, spawn_preload,
    spawn_warm_psos_only, terminate_worker_on_exit,
};
use crate::saves::{SaveEditorDraft, SaveInventory, apply_save_stats, inspect_save_slot, scan_saves};
use crate::sdks::{SdkUpdateNotice, SdkUpdateState, spawn_sdk_update_check};
use crate::theme::{Palette, apply_vice_theme};
use crate::tour::{TourAction, TourAnchors, draw_interactive_tour};
use crate::ui_controls::draw_controls_panel;
use crate::ui_game::draw_game_panel;
use crate::ui_graphics::draw_graphics_panel;
use crate::ui_home::draw_home_panel;
use crate::ui_mods::draw_mods_panel;
use crate::ui_others::draw_others_panel;
use crate::ui_perf::draw_performance_panel;
use crate::ui_saves::draw_saves_panel;
use crate::updater::{
    GITHUB_REPO_URL, UpdateState, open_url, spawn_update_check,
};

/// Shown on the Graphics and Performance tabs while the game runs: the
/// launcher writes its settings for the next launch, never into the running
/// game, and nothing here needs Windows restarted.
const SETTINGS_WHILE_RUNNING_NOTE: &str = "The game is running. Changes saved here apply after restarting the game. \
     To change graphics now, use the in-game F1 menu: most settings apply at once there.";

// --- Navigation Tabs ---
/// Identifies top-level sections in the sidebar and collapsed header strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Home,
    Graphics,
    Performance,
    Game,
    Controls,
    Saves,
    Mods,
    Advanced,
}

impl Tab {
    const ALL: [Self; 8] = [
        Self::Home,
        Self::Graphics,
        Self::Performance,
        Self::Game,
        Self::Controls,
        Self::Saves,
        Self::Mods,
        Self::Advanced,
    ];

    /// Maps a numeric tour index back to its matching Tab variant.
    fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::Home)
    }

    /// Returns the numeric index for this Tab variant.
    fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    /// Returns the sidebar label for this tab.
    fn title(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Graphics => "Graphics & Display",
            Self::Performance => "Performance",
            Self::Game => "Game & Paths",
            Self::Controls => "Controls",
            Self::Saves => "Save Manager",
            Self::Mods => "Mod Manager",
            Self::Advanced => "Others",
        }
    }

    /// Returns the localized sidebar & header label for the active language.
    fn localized_title(self, lang: &str) -> String {
        let key = match self {
            Self::Home => "tab.home",
            Self::Graphics => "tab.graphics",
            Self::Performance => "tab.performance",
            Self::Game => "tab.game",
            Self::Controls => "tab.controls",
            Self::Saves => "tab.saves",
            Self::Mods => "tab.mods",
            Self::Advanced => "tab.others",
        };
        tr(lang, key)
    }

    /// Returns the concise subtitle banner under non-Home page headers.
    fn subtitle(self) -> &'static str {
        match self {
            Self::Home => "",
            Self::Graphics => "Display modes, upscaling, Frame Generation, and world/CPU-bound graphics settings.",
            Self::Performance => "Shader & PSO compiler, storage streaming, and optional upscaler SDKs.",
            Self::Game => "Game folder auto-validation, SSD folder routing, and hardware preflight.",
            Self::Controls => "Interactive DualSense/Xbox diagram mapping and multi-context KB/M keybinds.",
            Self::Saves => "Inspect save progress, atomic backups, and live Save Editor.",
            Self::Mods => "",
            Self::Advanced => "Desktop shortcut, F2 Mod Menu toggle, guided tour, diagnostics, and runtime logs.",
        }
    }

    /// Returns the matching custom vector icon for this tab.
    fn icon(self) -> TabIcon {
        match self {
            Self::Home => TabIcon::Home,
            Self::Graphics => TabIcon::Graphics,
            Self::Performance => TabIcon::Performance,
            Self::Game => TabIcon::Game,
            Self::Controls => TabIcon::Controls,
            Self::Saves => TabIcon::Saves,
            Self::Mods => TabIcon::Mods,
            Self::Advanced => TabIcon::Others,
        }
    }
}

// --- Application State ---
/// Holds all persistent config, hardware telemetry, worker threads, and UI textures.
pub struct MiamiViceApp {
    cfg: LauncherConfig,
    saved_cfg: LauncherConfig,
    saved_snapshot: String,
    dirty: bool,
    hw: HardwareInfo,
    tab: Tab,
    gfx_subtab: usize,
    gfx_focus_key: String,
    perf_subtab: usize,
    perf_focus_key: String,
    mods_focus_key: String,
    ctrl_subtab: usize,
    controller_layout: ControllerLayout,
    detected_controller: ControllerLayout,
    ps_preview_override: bool,
    controller_auto_follow: bool,
    selected_pad_btn: Option<String>,
    last_pad_poll: Instant,
    quick_popup_open: bool,
    diag_expanded: bool,
    demo_progress: Option<f32>,
    ui_progress: f32,
    tour_open: bool,
    tour_step: usize,
    tour_dont_show: bool,
    tour_anchors: TourAnchors,
    bind_context: BindContext,
    capturing_bind: Option<String>,
    external_mods: Vec<ExternalMod>,
    status_toast: String,
    toast_until: Option<Instant>,
    worker: Arc<Mutex<WorkerState>>,
    updater: Arc<Mutex<UpdateState>>,
    sdk_updates: Arc<Mutex<SdkUpdateState>>,
    mod_updates: Arc<Mutex<crate::modcatalog::ModUpdateState>>,
    fs_watcher: crate::file_track::FsWatcher,
    runtime_info: crate::file_track::RuntimeBinaryInfo,
    bg_raw_frames: Vec<ColorImage>,
    bg_tex: Option<TextureHandle>,
    bg_blend_buf: Vec<Color32>,
    bg_cached_key: Option<(usize, usize, u16)>,
    bg_started: Instant,
    logo_tex: Option<TextureHandle>,
    github_tex: Option<TextureHandle>,
    tommy_tex: Option<TextureHandle>,
    palms_tex: Option<TextureHandle>,
    crim_tex: Vec<TextureHandle>,
    love_tex: Vec<TextureHandle>,
    ctrl_tex: Vec<TextureHandle>,
    nvidia_stats: CacheStats,
    amd_stats: CacheStats,
    cache_poll_pending: Arc<AtomicBool>,
    cache_poll_result: Arc<Mutex<Option<(CacheStats, CacheStats)>>>,
    last_cache_poll: Instant,
    game_val: GameValidation,
    save_inv: SaveInventory,
    selected_save_idx: Option<usize>,
    save_draft: SaveEditorDraft,
    save_job_result: Arc<Mutex<Option<Result<(SaveEditorDraft, Option<String>), String>>>>,
    last_dark_applied: Option<bool>,
    frame_tick: u32,
    upd_notes_expanded: bool,
    preflight_expanded: bool,
    preflight_dismissed: bool,
    tray_anim: Option<TrayAnim>,
    force_exit: bool,
    nv_heap: crate::nvheap::SharedHeap,
}

#[derive(Clone, Copy)]
enum TrayAnim {
    Hiding(Instant),
    Restoring(Instant),
}

impl MiamiViceApp {
    /// Initializes launcher state, hardware probe, embedded textures, and preview overrides.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_fonts(&cc.egui_ctx);
        let mut hw = HardwareInfo::detect(None);
        let mut cfg = LauncherConfig::load_or_default(&hw);
        hw.refresh_drive(&cfg.game_exe);

        let mut detected_controller = detect_connected_controller();
        let mut controller_layout = match detected_controller {
            ControllerLayout::DualSense
            | ControllerLayout::DualShock4
            | ControllerLayout::XboxSeries
            | ControllerLayout::Xbox360 => detected_controller,
            ControllerLayout::KeyboardMouse => ControllerLayout::DualSense,
        };
        let mut bind_context = BindContext::OnFoot;

        let preview_mode = std::env::var("MIVC_PREVIEW_STATE").or_else(|_| std::env::var("MIAMIVICE_PREVIEW_STATE")).ok();
        let mut tab = Tab::Home;
        let mut gfx_subtab = 0usize;
        let mut gfx_focus_key = String::from("preset");
        let mut perf_subtab = 0usize;
        let mut ctrl_subtab = if detected_controller == ControllerLayout::KeyboardMouse { 1 } else { 0 };
        let mut selected_pad_btn = None;
        let quick_popup_open = preview_mode.as_deref() == Some("home_quick");
        let mut upd_notes_expanded = false;
        let mut demo_progress = None;
        let mut tour_open = !cfg.tour_dismissed;
        let mut tour_step = 0usize;
        let updater = Arc::new(Mutex::new(UpdateState::default()));

        if let Some(mode) = preview_mode.as_deref() {
            tour_open = false;
            match mode {
                "home_update" | "home_update_notes" => {
                    cfg.dark_mode = true;
                    tab = Tab::Home;
                    upd_notes_expanded = mode == "home_update_notes";
                    if let Ok(mut st) = updater.lock() {
                        st.dismissed = false;
                        st.status = crate::updater::UpdateStatus::Available(crate::updater::UpdateRelease {
                            version: "1.2.1".into(),
                            html_url: "https://github.com/arshiatxd/miamiVice/releases/latest".into(),
                            download_url: Some("https://github.com/arshiatxd/miamiVice/releases/download/v1.2.1/MiamiVice-Setup-v1.2.1.exe".into()),
                            asset_name: Some("MiamiVice-Setup-v1.2.1.exe".into()),
                            asset_size: 29_900_000,
                            sha256: None,
                            notes: "What's New in v1.2.1\n\n- Fixed SDK updater GitHub fetching, dynamic updates, and live installed version titles\n- Added VISE v0.9.5, VI Emotes v2.0.1, and GTA VI Spotify Radio v0.3.3; removed manual-only mods\n- DLSS preset selection by GPU generation (RTX 20/30 keep K), RR driver <580 guard, and 16x AF default\n- HDR10 SDR fallback, idle shadow pruning, SDL 16ms idle poll, F1 65% opacity, F10 freed, raw (total) FPS".into(),
                        });
                    }
                }
                "collapsed_header" => {
                    cfg.dark_mode = true;
                    cfg.sidebar_open = false;
                }
                "tour_step1" => {
                    cfg.dark_mode = true;
                    cfg.sidebar_open = true;
                    tab = Tab::Game;
                    tour_open = true;
                    tour_step = 0;
                }
                "tour_step2" => {
                    cfg.dark_mode = true;
                    cfg.sidebar_open = true;
                    tab = Tab::Graphics;
                    tour_open = true;
                    tour_step = 1;
                }
                "home_clean" => {
                    cfg.dark_mode = true;
                    tab = Tab::Home;
                }
                "graphics" => {
                    cfg.dark_mode = true;
                    tab = Tab::Graphics;
                    gfx_subtab = 0;
                }
                "graphics_upscaling" => {
                    cfg.dark_mode = true;
                    tab = Tab::Graphics;
                    gfx_subtab = 1;
                    gfx_focus_key = "frame_gen".into();
                }
                "graphics_fg" => {
                    cfg.dark_mode = true;
                    tab = Tab::Graphics;
                    gfx_subtab = 1;
                }
                "graphics_world" => {
                    cfg.dark_mode = true;
                    tab = Tab::Graphics;
                    gfx_subtab = 2;
                    gfx_focus_key = "shader_replace".into();
                }
                "graphics_lighting" => {
                    cfg.dark_mode = true;
                    tab = Tab::Graphics;
                    gfx_subtab = 2;
                    gfx_focus_key = "postfx_depth_of_field".into();
                }
                "graphics_cpu" => {
                    cfg.dark_mode = true;
                    tab = Tab::Graphics;
                    gfx_subtab = 3;
                    gfx_focus_key = "small_cull".into();
                }
                "mini_progress" => {
                    cfg.dark_mode = true;
                    tab = Tab::Graphics;
                    gfx_subtab = 0;
                    demo_progress = Some(0.58);
                }
                "perf_sdks" => {
                    cfg.dark_mode = true;
                    tab = Tab::Performance;
                    perf_subtab = 2;
                }
                "performance_idle" => {
                    cfg.dark_mode = true;
                    tab = Tab::Performance;
                    perf_subtab = 0;
                    demo_progress = None;
                }
                "performance_busy" => {
                    cfg.dark_mode = true;
                    tab = Tab::Performance;
                    perf_subtab = 0;
                    demo_progress = Some(0.45);
                }
                "performance_paused" => {
                    cfg.dark_mode = true;
                    tab = Tab::Performance;
                    perf_subtab = 0;
                    demo_progress = Some(0.92);
                }
                "performance_streaming" => {
                    cfg.dark_mode = true;
                    tab = Tab::Performance;
                    perf_subtab = 1;
                }
                "controls_controller" => {
                    cfg.dark_mode = true;
                    tab = Tab::Controls;
                    ctrl_subtab = 0;
                    controller_layout = ControllerLayout::DualSense;
                    selected_pad_btn = Some("Cross".into());
                }
                "controls_dualsense" => {
                    cfg.dark_mode = true;
                    tab = Tab::Controls;
                    ctrl_subtab = 2;
                    controller_layout = ControllerLayout::DualSense;
                    cfg.ds_lightbar_mode = "custom".into();
                }
                "controls_xbox" => {
                    cfg.dark_mode = true;
                    tab = Tab::Controls;
                    ctrl_subtab = 0;
                    controller_layout = ControllerLayout::XboxSeries;
                    selected_pad_btn = Some("RB".into());
                }
                "controls_ps4" => {
                    cfg.dark_mode = true;
                    tab = Tab::Controls;
                    ctrl_subtab = 0;
                    controller_layout = ControllerLayout::DualShock4;
                    selected_pad_btn = Some("X".into());
                }
                "controls_kbm" => {
                    cfg.dark_mode = true;
                    tab = Tab::Controls;
                    ctrl_subtab = 1;
                    bind_context = BindContext::Aircraft;
                }
                "saves_editor" => {
                    cfg.dark_mode = true;
                    tab = Tab::Saves;
                }
                "game" => {
                    cfg.dark_mode = true;
                    tab = Tab::Game;
                }
                "mods" => {
                    cfg.dark_mode = true;
                    tab = Tab::Mods;
                }
                "others" => {
                    cfg.dark_mode = true;
                    tab = Tab::Advanced;
                }
                "others_fa_rtl" => {
                    cfg.dark_mode = true;
                    tab = Tab::Advanced;
                    cfg.launcher_language = "fa".into();
                }
                _ => {
                    cfg.dark_mode = true;
                    tab = Tab::Home;
                }
            }
        } else {
            spawn_update_check(Arc::clone(&updater), Some(cc.egui_ctx.clone()), false);
        }

        let ps_preview_override = matches!(
            preview_mode.as_deref(),
            Some("controls_dualsense" | "controls_ps4" | "controls_controller")
        );
        if ps_preview_override {
            detected_controller = if preview_mode.as_deref() == Some("controls_ps4") {
                ControllerLayout::DualShock4
            } else {
                ControllerLayout::DualSense
            };
        }

        let sdk_updates = Arc::new(Mutex::new(SdkUpdateState::default()));
        if preview_mode.as_deref() == Some("perf_sdks") {
            let mut st = sdk_updates.lock().unwrap_or_else(|e| e.into_inner());
            st.checked_once = true;
            st.notices.push(SdkUpdateNotice {
                id: "streamline".into(),
                name: "NVIDIA Streamline".into(),
                installed_ver: "2.14.15".into(),
                latest_ver: "v2.14.16".into(),
                can_auto_update: true,
                release_url: "https://github.com/NVIDIA-RTX/Streamline/releases".into(),
                resolved: None,
            });
        } else if preview_mode.is_none() {
            spawn_sdk_update_check(cfg.runtime_dir.clone(), Arc::clone(&sdk_updates));
        }

        if preview_mode.is_some() && std::env::var("MIVC_PREVIEW_THEME").as_deref() == Ok("light") {
            cfg.dark_mode = false;
        }
        let pal = if cfg.dark_mode { Palette::dark() } else { Palette::light() };
        apply_vice_theme(&cc.egui_ctx, &pal);

        let logo_tex = load_logo().map(|img| cc.egui_ctx.load_texture("mv_logo", img, TextureOptions::LINEAR));
        let github_tex = load_github_icon().map(|img| cc.egui_ctx.load_texture("mv_github", img, TextureOptions::LINEAR));
        let tommy_tex = Some(cc.egui_ctx.load_texture("mv_tommy", load_tommy(), TextureOptions::LINEAR));
        let palms_tex = Some(cc.egui_ctx.load_texture("mv_palms", load_palms(), TextureOptions::LINEAR));
        let crim_tex = load_criminal_icons()
            .into_iter()
            .enumerate()
            .map(|(i, im)| cc.egui_ctx.load_texture(format!("mv_crim_{i}"), im, TextureOptions::LINEAR))
            .collect();
        let love_tex = load_love_icons()
            .into_iter()
            .enumerate()
            .map(|(i, im)| cc.egui_ctx.load_texture(format!("mv_love_{i}"), im, TextureOptions::LINEAR))
            .collect();
        let ctrl_tex = load_controller_images()
            .into_iter()
            .enumerate()
            .map(|(i, im)| cc.egui_ctx.load_texture(format!("mv_ctrl_{i}"), im, TextureOptions::LINEAR))
            .collect();

        let bg_raw_frames: Vec<ColorImage> = load_bg_frames().into_iter().map(|(img, _)| img).collect();
        let (bg_tex, bg_blend_buf) = if let Some(first) = bg_raw_frames.first() {
            let tex = cc.egui_ctx.load_texture("mv_bg_composited", first.clone(), TextureOptions::LINEAR);
            (Some(tex), first.pixels.clone())
        } else {
            (None, Vec::new())
        };

        let nvidia_stats = scan_cache_stats(&Path::new(&cfg.cache_root).join("nvidia"));
        let amd_stats = scan_cache_stats(&Path::new(&cfg.cache_root).join("amd"));
        let game_val = validate_game_path(&cfg.game_exe);
        let save_inv = scan_saves(Path::new(&cfg.data_root));
        let selected_save_idx = if !save_inv.slots.is_empty() && tab == Tab::Saves { Some(0) } else { None };
        let mut save_draft = SaveEditorDraft::default();
        if let Some(i) = selected_save_idx
            && let Some(slot) = save_inv.slots.get(i)
        {
            let vexe = runtime_exe_path(&cfg);
            let gexe = PathBuf::from(&cfg.game_exe);
            if let Ok(loaded) = inspect_save_slot(&vexe, &gexe, slot) {
                save_draft = loaded;
            }
        }

        let mut worker_state = WorkerState::default();
        if std::env::var("MIVC_PREVIEW_STATE").or_else(|_| std::env::var("MIAMIVICE_PREVIEW_STATE")).as_deref() == Ok("performance_paused") {
            worker_state.paused = true;
            worker_state.progress = 0.92;
            worker_state.status = "Paused at 92% — click Play to resume".into();
        } else {
            worker_state.status = "Ready.".into();
        }
        worker_state.push_log(format!(
            "Detected: {} ({} GB VRAM, DXR={}) | {} GB RAM | {} threads | {}",
            hw.gpu_name,
            (hw.vram_mb as f64 / 1024.0).round() as u64,
            hw.dxr_supported,
            (hw.total_ram_mb as f64 / 1024.0).round() as u64,
            hw.logical_cpus,
            hw.game_drive_label
        ));

        let saved_cfg = cfg.clone();
        let saved_snapshot = dirty_snapshot(&cfg);
        let tour_dont_show = cfg.tour_dismissed;
        let external_mods = scan_external_mods(&cfg.runtime_dir);
        let ui_progress = demo_progress.unwrap_or(0.0);
        let nv_heap: crate::nvheap::SharedHeap = Arc::new(Mutex::new(crate::nvheap::HeapStatus::Unchecked));
        if hw.vendor == GpuVendor::Nvidia && preview_mode.is_none() {
            crate::nvheap::spawn_check(runtime_exe_path(&cfg), nv_heap.clone());
        }
        if preview_mode.is_none() {
            crate::tray::init(&cc.egui_ctx);
        }
        crate::download::set_context(&cc.egui_ctx);
        let mod_updates = Arc::new(Mutex::new(crate::modcatalog::ModUpdateState::default()));
        if preview_mode.is_none() {
            crate::modcatalog::spawn_mod_local_check(cfg.runtime_dir.clone(), Arc::clone(&mod_updates));
        }
        let mut fs_watcher = crate::file_track::FsWatcher::new();
        fs_watcher.sync_paths(&cfg.runtime_dir, &cfg.cache_root, &cfg.data_root, &cfg.game_exe);
        let runtime_info = crate::file_track::inspect_runtime_binary(&runtime_exe_path(&cfg));

        Self {
            last_dark_applied: Some(cfg.dark_mode),
            cfg,
            saved_cfg,
            saved_snapshot,
            dirty: false,
            hw,
            tab,
            gfx_subtab,
            gfx_focus_key,
            perf_subtab,
            perf_focus_key: "dstorage_hdd".into(),
            mods_focus_key: "mod_menu".into(),
            ctrl_subtab,
            controller_layout,
            detected_controller,
            ps_preview_override,
            controller_auto_follow: true,
            selected_pad_btn,
            last_pad_poll: Instant::now(),
            quick_popup_open,
            upd_notes_expanded,
            preflight_expanded: false,
            preflight_dismissed: false,
            tray_anim: None,
            force_exit: false,
            diag_expanded: false,
            demo_progress,
            ui_progress,
            tour_open,
            tour_step,
            tour_dont_show,
            tour_anchors: TourAnchors::default(),
            bind_context,
            capturing_bind: None,
            external_mods,
            status_toast: String::new(),
            toast_until: None,
            worker: Arc::new(Mutex::new(worker_state)),
            updater,
            sdk_updates,
            mod_updates,
            fs_watcher,
            runtime_info,
            bg_raw_frames,
            bg_tex,
            bg_blend_buf,
            bg_cached_key: None,
            bg_started: Instant::now(),
            logo_tex,
            github_tex,
            tommy_tex,
            palms_tex,
            crim_tex,
            love_tex,
            ctrl_tex,
            nvidia_stats,
            amd_stats,
            cache_poll_pending: Arc::new(AtomicBool::new(false)),
            cache_poll_result: Arc::new(Mutex::new(None)),
            last_cache_poll: Instant::now(),
            game_val,
            save_inv,
            selected_save_idx,
            save_draft,
            save_job_result: Arc::new(Mutex::new(None)),
            frame_tick: 0,
            nv_heap,
        }
    }

    /// Computes active Dark/Light color palette.
    fn palette(&self) -> Palette {
        if self.cfg.dark_mode { Palette::dark() } else { Palette::light() }
    }

    /// Compares non-chrome configuration JSON against last saved baseline to toggle Save All visibility.
    fn refresh_dirty(&mut self) {
        self.dirty = dirty_snapshot(&self.cfg) != self.saved_snapshot;
    }

    /// Displays a transient toast notification for 5 seconds.
    fn set_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = msg.into();
        self.toast_until = Some(Instant::now() + Duration::from_secs(5));
    }

    /// Rescans NVIDIA and AMD shader/pipeline disk caches.
    fn refresh_cache_stats(&mut self) {
        self.nvidia_stats = scan_cache_stats(&Path::new(&self.cfg.cache_root).join("nvidia"));
        self.amd_stats = scan_cache_stats(&Path::new(&self.cfg.cache_root).join("amd"));
    }

    /// Rescans save containers and backups under the active data root.
    fn refresh_saves(&mut self) {
        self.save_inv = scan_saves(Path::new(&self.cfg.data_root));
        if let Some(idx) = self.selected_save_idx
            && idx >= self.save_inv.slots.len()
        {
            self.selected_save_idx = if self.save_inv.slots.is_empty() { None } else { Some(0) };
        }
        self.save_draft.loaded_for_dir = None;
    }

    /// Spawns background save inspection for the selected save container.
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
        let vexe = runtime_exe_path(&self.cfg);
        let gexe = PathBuf::from(&self.cfg.game_exe);
        let sink = Arc::clone(&self.save_job_result);
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let res = inspect_save_slot(&vexe, &gexe, &slot).map(|d| (d, None));
            *sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
            ctx_c.request_repaint();
        });
    }

    /// Spawns background save patching and JOAAT/HMAC re-signing for the selected container.
    fn start_apply_selected_save(&mut self, ctx: &egui::Context) {
        let Some(idx) = self.selected_save_idx else { return };
        let Some(slot) = self.save_inv.slots.get(idx).cloned() else { return };
        if self.save_draft.loading || self.game_running() {
            return;
        }
        self.save_draft.loading = true;
        self.save_draft.error_message = None;
        self.save_draft.status_message = format!("Backing up, patching & re-signing {}...", slot.slot_id);
        let vexe = runtime_exe_path(&self.cfg);
        let gexe = PathBuf::from(&self.cfg.game_exe);
        let inv = self.save_inv.clone();
        let draft = self.save_draft.clone();
        let sink = Arc::clone(&self.save_job_result);
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let res = apply_save_stats(&vexe, &gexe, &inv, &slot, &draft)
                .map(|updated| (updated, Some(format!("Saved & re-signed {} cleanly.", slot.slot_id))));
            *sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
            ctx_c.request_repaint();
        });
    }

    /// True while the game process the launcher started is still running.
    fn game_running(&self) -> bool {
        let st = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        st.busy && st.active_task == crate::runner::ActiveTask::GameRunning
    }

    /// Polls asynchronous save inspect/apply completion results.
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

    /// Revalidates game files, drive type, SSD paths, cache stats, and save inventory.
    fn refresh_game_validation(&mut self) {
        self.hw.refresh_drive(&self.cfg.game_exe);
        self.game_val = validate_game_path(&self.cfg.game_exe);
        self.cfg.auto_assign_ssd_paths(&self.hw);
        self.refresh_cache_stats();
        self.refresh_saves();
    }

    /// Saves launcher JSON, controls.ini, and game settings.xml.
    fn save_with_feedback(&mut self) {
        match self.cfg.save_all() {
            Ok(()) => {
                self.saved_cfg = self.cfg.clone();
                self.saved_snapshot = dirty_snapshot(&self.cfg);
                self.dirty = false;
                self.set_toast(crate::i18n::translate_ui("Saved & applied all settings."));
            }
            Err(e) => self.set_toast(format!("Save error: {e}")),
        }
    }

    /// Discards unsaved edits and restores the last saved configuration snapshot while keeping live UI chrome.
    fn revert_all(&mut self) {
        let live_dark = self.cfg.dark_mode;
        let live_sidebar = self.cfg.sidebar_open;
        let live_tour = self.cfg.tour_dismissed;
        let live_log_h = self.cfg.log_panel_height;
        let live_pending = self.cfg.pending_shader_task.clone();
        self.cfg = self.saved_cfg.clone();
        self.cfg.dark_mode = live_dark;
        self.cfg.sidebar_open = live_sidebar;
        self.cfg.tour_dismissed = live_tour;
        self.cfg.log_panel_height = live_log_h;
        self.cfg.pending_shader_task = live_pending;
        self.hw.refresh_drive(&self.cfg.game_exe);
        self.saved_snapshot = dirty_snapshot(&self.saved_cfg);
        self.dirty = false;
        self.set_toast(crate::i18n::translate_ui("Reverted unsaved changes."));
    }

    /// Polls shader/PSO cache folders asynchronously every 5s (or immediately on watcher events).
    fn poll_live_cache_stats(&mut self, ctx: &egui::Context) {
        if let Some((nv, amd)) = self.cache_poll_result.lock().unwrap_or_else(|e| e.into_inner()).take() {
            self.nvidia_stats = nv;
            self.amd_stats = amd;
        }
        if self.last_cache_poll.elapsed() < Duration::from_millis(5000) {
            return;
        }
        self.last_cache_poll = Instant::now();
        if self.cache_poll_pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let cache_root = PathBuf::from(&self.cfg.cache_root);
        let pending = Arc::clone(&self.cache_poll_pending);
        let result = Arc::clone(&self.cache_poll_result);
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let nv = scan_cache_stats(&cache_root.join("nvidia"));
            let amd = scan_cache_stats(&cache_root.join("amd"));
            *result.lock().unwrap_or_else(|e| e.into_inner()) = Some((nv, amd));
            pending.store(false, Ordering::Release);
            ctx_c.request_repaint();
        });
    }

    /// True only when a PlayStation controller is detected (or during PlayStation UI preview).
    fn show_ps_controls(&self) -> bool {
        self.detected_controller.is_playstation() || self.ps_preview_override
    }

    /// Returns count of pending SDK updates detected from GitHub or hash mismatches.
    fn sdk_update_count(&self) -> usize {
        self.sdk_updates.lock().unwrap_or_else(|e| e.into_inner()).notices.len()
    }

    /// Returns count of pending catalog mod updates detected locally or from GitHub.
    fn mod_update_count(&self) -> usize {
        self.mod_updates.lock().unwrap_or_else(|e| e.into_inner()).notices.len()
    }

    /// Triggers animated minimize-to-tray when enabled, or closes the launcher normally (title-bar X).
    fn request_hide_or_close(&mut self, ctx: &egui::Context) {
        if self.cfg.minimize_to_tray && !self.force_exit {
            if self.tray_anim.is_none() {
                self.tray_anim = Some(TrayAnim::Hiding(Instant::now()));
            }
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// After a game launch the launcher only minimizes (to the tray when enabled) so the game link stays alive.
    fn minimize_after_launch(&mut self, ctx: &egui::Context) {
        if self.cfg.minimize_to_tray {
            if self.tray_anim.is_none() {
                self.tray_anim = Some(TrayAnim::Hiding(Instant::now()));
            }
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }

    /// Starts shader compilation or PSO warmup tasks under the active GPU vendor route.
    fn start_shader_task(&mut self, task_id: &str, vendor: GpuVendor) {
        self.cfg.pending_shader_task = task_id.to_string();
        let _ = self.cfg.save_json_only();
        match task_id {
            "compile_only" => spawn_compile_shaders_only(self.cfg.clone(), self.hw.clone(), vendor, Arc::clone(&self.worker)),
            "warm_active" => spawn_warm_psos_only(self.cfg.clone(), self.hw.clone(), vendor, true, Arc::clone(&self.worker)),
            "warm_all" => spawn_warm_psos_only(self.cfg.clone(), self.hw.clone(), vendor, false, Arc::clone(&self.worker)),
            _ => spawn_preload(self.cfg.clone(), self.hw.clone(), vendor, Arc::clone(&self.worker)),
        }
    }

    /// Resumes the last interrupted shader/PSO compilation task.
    fn resume_pending_shader_task(&mut self) {
        let task = self.cfg.pending_shader_task.clone();
        if task.is_empty() {
            return;
        }
        // A job saved without a vendor resumes on the cache route in use, a forced route included.
        let vendor = self.cfg.effective_vendor(&self.hw);
        let (task_id, v) = if let Some(rest) = task.strip_prefix("amd:") {
            (rest, GpuVendor::Amd)
        } else if let Some(rest) = task.strip_prefix("nvidia:") {
            (rest, GpuVendor::Nvidia)
        } else {
            (task.as_str(), vendor)
        };
        self.start_shader_task(task_id, v);
    }

    /// Interpolates animated background frames smoothly for Home screen playback.
    fn current_bg_tex(&mut self) -> Option<&TextureHandle> {
        let n = self.bg_raw_frames.len();
        if n == 0 {
            return None;
        }
        if n == 1 {
            return self.bg_tex.as_ref();
        }
        let phase = (self.bg_started.elapsed().as_secs_f32() / 4.0) % 2.0;
        let tri = if phase <= 1.0 { phase } else { 2.0 - phase };
        let pos = tri * ((n - 1) as f32);
        let idx0 = (pos.floor() as usize).min(n - 1);
        let idx1 = (idx0 + 1).min(n - 1);
        let t = pos - pos.floor();
        let w1 = ((t * t * (3.0 - 2.0 * t)) * 256.0).round().clamp(0.0, 256.0) as u16;
        if self.bg_cached_key != Some((idx0, idx1, w1)) {
            let f0 = &self.bg_raw_frames[idx0];
            let f1 = &self.bg_raw_frames[idx1];
            let w0 = 256 - w1;
            if f0.pixels.len() == f1.pixels.len() && self.bg_blend_buf.len() == f0.pixels.len() {
                for ((dst, p0), p1) in self.bg_blend_buf.iter_mut().zip(f0.pixels.iter()).zip(f1.pixels.iter()) {
                    let r = ((p0.r() as u16 * w0 + p1.r() as u16 * w1 + 128) >> 8) as u8;
                    let g = ((p0.g() as u16 * w0 + p1.g() as u16 * w1 + 128) >> 8) as u8;
                    let b = ((p0.b() as u16 * w0 + p1.b() as u16 * w1 + 128) >> 8) as u8;
                    *dst = Color32::from_rgb(r, g, b);
                }
                if let Some(tex) = &mut self.bg_tex {
                    tex.set(ColorImage { size: f0.size, pixels: self.bg_blend_buf.clone() }, TextureOptions::LINEAR);
                }
            }
            self.bg_cached_key = Some((idx0, idx1, w1));
        }
        self.bg_tex.as_ref()
    }

    /// Switches active launcher tab and refreshes tab-specific inventories.
    fn select_tab(&mut self, t: Tab) {
        self.tab = t;
        self.quick_popup_open = false;
        match t {
            Tab::Saves => self.refresh_saves(),
            Tab::Game => self.refresh_game_validation(),
            Tab::Mods => self.external_mods = scan_external_mods(&self.cfg.runtime_dir),
            _ => {}
        }
    }

    // --- Top Bar (Single Centerline) ---
    /// Renders the custom titlebar with logos, fading icons, conditional PS controller shortcut, theme switch, and window controls strictly aligned to `cy`.
    fn draw_merged_topbar(&mut self, ctx: &egui::Context, pal: &Palette, rtl: bool) {
        egui::TopBottomPanel::top("merged_topbar")
            .exact_height(56.0)
            .frame(
                Frame::new()
                    .fill(pal.bg_topbar)
                    .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.35)))
                    .inner_margin(Margin::symmetric(14, 0)),
            )
            .show(ctx, |ui| {
                let row = ui.max_rect();
                let cy = row.center().y;
                let dir: f32 = if rtl { -1.0 } else { 1.0 };
                let mut cur_x = if rtl { row.right() } else { row.left() };

                if let Some(tex) = &self.logo_tex {
                    let sz = tex.size_vec2();
                    let logo_h = 36.0;
                    let logo_w = logo_h * (sz.x / sz.y.max(1.0));
                    let logo_r = Rect::from_center_size(Pos2::new(cur_x + dir * (logo_w * 0.5), cy), Vec2::new(logo_w, logo_h));
                    ui.painter().image(
                        tex.id(),
                        logo_r,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    cur_x += dir * (logo_w + 14.0);
                }

                let width_t = ctx.animate_bool_with_time(egui::Id::new("sidebar_slide_anim"), self.cfg.sidebar_open, 0.22);
                let header_alpha = (1.0 - width_t).clamp(0.0, 1.0);
                if header_alpha > 0.02 {
                    let a_u8 = (255.0 * header_alpha).round() as u8;
                    for &t in &Tab::ALL {
                        let r = Rect::from_center_size(Pos2::new(cur_x + dir * 15.0, cy), Vec2::splat(30.0));
                        let resp = ui.interact(r, ui.id().with(("hdr_tab", t.index())), Sense::click());
                        let sel = self.tab == t;
                        if sel || resp.hovered() {
                            let fill_col = if sel {
                                pal.pink_deep.gamma_multiply(if pal.dark { 0.34 } else { 0.22 })
                            } else {
                                pal.card_alt.gamma_multiply(0.75)
                            };
                            ui.painter().rect_filled(
                                r,
                                CornerRadius::same(6),
                                Color32::from_rgba_unmultiplied(fill_col.r(), fill_col.g(), fill_col.b(), ((fill_col.a() as f32) * header_alpha) as u8),
                            );
                        }
                        let base_col = if sel { pal.pink } else if resp.hovered() { pal.cyan } else { pal.text_muted };
                        let icon_col = Color32::from_rgba_unmultiplied(base_col.r(), base_col.g(), base_col.b(), a_u8);
                        paint_tab_icon(ui.painter(), r.center(), 8.0, t.icon(), icon_col);
                        if sel {
                            ui.painter().line_segment(
                                [Pos2::new(r.left() + 6.0, r.bottom() - 2.0), Pos2::new(r.right() - 6.0, r.bottom() - 2.0)],
                                Stroke::new(2.0_f32, icon_col),
                            );
                        }
                        if resp.on_hover_text(t.localized_title(&self.cfg.launcher_language)).clicked() {
                            self.select_tab(t);
                        }
                        cur_x += dir * 34.0;
                    }
                    if self.dirty {
                        cur_x += dir * 4.0;
                        let sr_r = Rect::from_center_size(Pos2::new(cur_x + dir * 15.0, cy), Vec2::splat(30.0));
                        let sr_resp = ui.interact(sr_r, ui.id().with("hdr_save_all"), Sense::click());
                        let bg = if sr_resp.hovered() { pal.magenta } else { pal.card_alt };
                        ui.painter().rect_filled(
                            sr_r,
                            CornerRadius::same(6),
                            Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), ((bg.a() as f32) * header_alpha) as u8),
                        );
                        paint_floppy_icon(
                            ui.painter(),
                            sr_r.center(),
                            7.5,
                            Color32::from_rgba_unmultiplied(pal.cyan.r(), pal.cyan.g(), pal.cyan.b(), a_u8),
                        );
                        if sr_resp.on_hover_text(tr(&self.cfg.launcher_language, "btn.save_all")).clicked() {
                            self.save_with_feedback();
                        }
                        cur_x += dir * 34.0;

                        let rv_r = Rect::from_center_size(Pos2::new(cur_x + dir * 15.0, cy), Vec2::splat(30.0));
                        let rv_resp = ui.interact(rv_r, ui.id().with("hdr_revert_all"), Sense::click());
                        let rv_bg = if rv_resp.hovered() { pal.card_alt } else { pal.card_alt.gamma_multiply(0.75) };
                        ui.painter().rect_filled(
                            rv_r,
                            CornerRadius::same(6),
                            Color32::from_rgba_unmultiplied(rv_bg.r(), rv_bg.g(), rv_bg.b(), ((rv_bg.a() as f32) * header_alpha) as u8),
                        );
                        paint_revert_icon(
                            ui.painter(),
                            rv_r.center(),
                            6.6,
                            Color32::from_rgba_unmultiplied(pal.peach.r(), pal.peach.g(), pal.peach.b(), a_u8),
                        );
                        if rv_resp.on_hover_text(tr(&self.cfg.launcher_language, "btn.revert")).clicked() {
                            self.revert_all();
                        }
                        cur_x += dir * 34.0;
                    }
                }

                let edge_dir: f32 = if rtl { 1.0 } else { -1.0 };
                let anchor_x = if rtl { row.left() + 15.0 } else { row.right() - 15.0 };
                let close_r = Rect::from_center_size(Pos2::new(anchor_x, cy), Vec2::splat(28.0));
                let max_r = Rect::from_center_size(Pos2::new(anchor_x + edge_dir * 32.0, cy), Vec2::splat(28.0));
                let min_r = Rect::from_center_size(Pos2::new(anchor_x + edge_dir * 64.0, cy), Vec2::splat(28.0));
                let theme_r = Rect::from_center_size(Pos2::new(anchor_x + edge_dir * 102.0, cy), Vec2::splat(28.0));
                let mut inner_edge_x = if rtl { theme_r.right() } else { theme_r.left() };

                if self.show_ps_controls() {
                    let ps_r = Rect::from_center_size(Pos2::new(anchor_x + edge_dir * 136.0, cy), Vec2::splat(28.0));
                    let ps_resp = ui.interact(ps_r, ui.id().with("hdr_ps_ctrl"), Sense::click());
                    let ps_active = self.tab == Tab::Controls && self.ctrl_subtab == 0;
                    if ps_active || ps_resp.hovered() {
                        ui.painter().rect_filled(
                            ps_r,
                            CornerRadius::same(6),
                            if ps_active { pal.pink_deep.gamma_multiply(0.32) } else { pal.card_alt.gamma_multiply(0.75) },
                        );
                    }
                    let [lr, lg, lb] = self.cfg.ds_lightbar_rgb;
                    let accent = Color32::from_rgb(lr, lg, lb);
                    let fg = if ps_active { pal.pink } else if ps_resp.hovered() { pal.cyan } else { pal.text };
                    paint_ps_controller_icon(ui.painter(), ps_r.center(), 11.5, fg, accent);
                    if ps_resp.on_hover_text(tr(&self.cfg.launcher_language, "ps.tooltip")).clicked() {
                        self.select_tab(Tab::Controls);
                        self.ctrl_subtab = 0;
                        if self.detected_controller.is_playstation() {
                            self.controller_layout = self.detected_controller;
                        }
                    }
                    inner_edge_x = if rtl { ps_r.right() } else { ps_r.left() };
                }

                let drag_span = if rtl { cur_x - inner_edge_x } else { inner_edge_x - cur_x };
                if drag_span > 20.0 {
                    let (d_min_x, d_max_x) = if rtl {
                        (inner_edge_x + 6.0, cur_x - 4.0)
                    } else {
                        (cur_x + 4.0, inner_edge_x - 6.0)
                    };
                    let drag_r = Rect::from_min_max(Pos2::new(d_min_x, row.top() + 4.0), Pos2::new(d_max_x, row.bottom() - 4.0));
                    let drag_resp = ui.interact(drag_r, ui.id().with("hdr_drag"), Sense::click_and_drag());
                    if drag_resp.drag_started() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    if drag_resp.double_clicked() {
                        let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
                    }
                }

                let t_resp = ui.interact(theme_r, ui.id().with("hdr_theme"), Sense::click());
                if t_resp.hovered() {
                    ui.painter().rect_filled(theme_r, CornerRadius::same(6), pal.card_alt.gamma_multiply(0.75));
                }
                let mono_col = if t_resp.hovered() { pal.text } else { pal.text_muted };
                if self.cfg.dark_mode {
                    paint_moon_icon(ui.painter(), theme_r.center(), 7.0, mono_col, pal.bg_topbar);
                } else {
                    paint_sun_icon(ui.painter(), theme_r.center(), 7.0, mono_col);
                }
                if t_resp.on_hover_text(if self.cfg.dark_mode { "Switch to Light Mode" } else { "Switch to Dark Mode" }).clicked() {
                    self.cfg.dark_mode = !self.cfg.dark_mode;
                    self.saved_cfg.dark_mode = self.cfg.dark_mode;
                    let _ = self.cfg.save_json_only();
                }

                if center_win_btn(ui, pal, min_r, "win_min", WinBtnKind::Minimize, "Minimize") {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                if center_win_btn(ui, pal, max_r, "win_max", WinBtnKind::Maximize, "Maximize / Restore") {
                    let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
                }
                let mut close_clicked = false;
                if center_win_btn(ui, pal, close_r, "win_cls", WinBtnKind::Close, "Close") {
                    close_clicked = true;
                }
                if close_clicked {
                    self.request_hide_or_close(ctx);
                }
            });
    }

    // --- Animated Sidebar ---
    /// Renders the collapsible sidebar navigation, Save All / Revert actions, SDK update badge, and footer metadata.
    fn draw_sidebar_animated(&mut self, ctx: &egui::Context, pal: &Palette, rtl: bool) -> f32 {
        let width_t = ctx.animate_bool_with_time(egui::Id::new("sidebar_slide_anim"), self.cfg.sidebar_open, 0.22);
        if width_t <= 0.01 {
            return 0.0;
        }
        let target_w = 196.0 * width_t;
        let sdk_upd = self.sdk_update_count();
        let mod_upd = self.mod_update_count();
        let lang = self.cfg.launcher_language.clone();
        let panel = if rtl {
            egui::SidePanel::right("sidebar")
        } else {
            egui::SidePanel::left("sidebar")
        };
        panel
            .exact_width(target_w)
            .resizable(false)
            .frame(Frame::new().fill(pal.bg_sidebar).stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.4))))
            .show(ctx, |ui| {
                ui.set_clip_rect(ui.max_rect());
                ui.add_space(12.0);
                let mut switch_to = None;
                for &t in &Tab::ALL {
                    let selected = self.tab == t;
                    let row_w = (ui.available_width() - 16.0).max(10.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, 36.0), Sense::click());
                        let fill = if selected {
                            pal.pink_deep.gamma_multiply(if pal.dark { 0.34 } else { 0.22 })
                        } else if resp.hovered() {
                            pal.card_alt.gamma_multiply(0.75)
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
                        let (icon_x, label_x, label_align) = if rtl {
                            (rect.right() - 18.0, rect.right() - 34.0, egui::Align2::RIGHT_CENTER)
                        } else {
                            (rect.left() + 18.0, rect.left() + 34.0, egui::Align2::LEFT_CENTER)
                        };
                        paint_tab_icon(
                            ui.painter(),
                            Pos2::new(icon_x, rect.center().y),
                            7.6,
                            t.icon(),
                            if selected { pal.cyan } else if resp.hovered() { pal.pink } else { pal.text_muted },
                        );
                        ui.painter().text(
                            Pos2::new(label_x, rect.center().y),
                            label_align,
                            t.localized_title(&lang),
                            FontId::proportional(14.0),
                            if selected { pal.pink } else { pal.text },
                        );
                        if t == Tab::Performance && sdk_upd > 0 {
                            let badge_x = if rtl { rect.left() + 14.0 } else { rect.right() - 14.0 };
                            let br = Rect::from_center_size(Pos2::new(badge_x, rect.center().y), Vec2::new(18.0, 16.0));
                            ui.painter().rect_filled(br, CornerRadius::same(8), pal.cyan.gamma_multiply(0.24));
                            ui.painter().text(
                                br.center(),
                                egui::Align2::CENTER_CENTER,
                                format!("{sdk_upd}"),
                                FontId::proportional(10.0),
                                pal.cyan,
                            );
                        }
                        if t == Tab::Mods && mod_upd > 0 {
                            let badge_x = if rtl { rect.left() + 14.0 } else { rect.right() - 14.0 };
                            let br = Rect::from_center_size(Pos2::new(badge_x, rect.center().y), Vec2::new(18.0, 16.0));
                            ui.painter().rect_filled(br, CornerRadius::same(8), pal.peach.gamma_multiply(0.26));
                            ui.painter().text(
                                br.center(),
                                egui::Align2::CENTER_CENTER,
                                format!("{mod_upd}"),
                                FontId::proportional(10.0),
                                pal.peach,
                            );
                        }
                        if resp.clicked() {
                            switch_to = Some(t);
                        }
                    });
                    ui.add_space(3.0);
                }
                if let Some(t) = switch_to {
                    self.select_tab(t);
                }

                if self.dirty {
                    ui.add_space(6.0);
                    let row_w = (ui.available_width() - 16.0).max(10.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        let (s_rect, s_resp) = ui.allocate_exact_size(Vec2::new(row_w, 34.0), Sense::click());
                        let fill = if s_resp.hovered() {
                            pal.magenta
                        } else {
                            pal.pink_deep.gamma_multiply(if pal.dark { 0.42 } else { 0.28 })
                        };
                        ui.painter().rect(s_rect, CornerRadius::same(6), fill, Stroke::new(1.0_f32, pal.cyan), egui::StrokeKind::Inside);
                        let (fl_x, tx_x, tx_align) = if rtl {
                            (s_rect.right() - 18.0, s_rect.right() - 34.0, egui::Align2::RIGHT_CENTER)
                        } else {
                            (s_rect.left() + 18.0, s_rect.left() + 34.0, egui::Align2::LEFT_CENTER)
                        };
                        paint_floppy_icon(ui.painter(), Pos2::new(fl_x, s_rect.center().y), 7.4, Color32::WHITE);
                        ui.painter().text(Pos2::new(tx_x, s_rect.center().y), tx_align, tr(&lang, "btn.save_all"), FontId::proportional(13.5), Color32::WHITE);
                        if s_resp.on_hover_text("Save all modified settings").clicked() {
                            self.save_with_feedback();
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        let (r_rect, r_resp) = ui.allocate_exact_size(Vec2::new(row_w, 28.0), Sense::click());
                        let fill = if r_resp.hovered() { pal.card_alt } else { pal.card.gamma_multiply(0.85) };
                        ui.painter().rect(r_rect, CornerRadius::same(6), fill, Stroke::new(1.0_f32, pal.border.gamma_multiply(0.6)), egui::StrokeKind::Inside);
                        let (ic_x, tx_x, tx_align) = if rtl {
                            (r_rect.right() - 18.0, r_rect.right() - 34.0, egui::Align2::RIGHT_CENTER)
                        } else {
                            (r_rect.left() + 18.0, r_rect.left() + 34.0, egui::Align2::LEFT_CENTER)
                        };
                        paint_revert_icon(ui.painter(), Pos2::new(ic_x, r_rect.center().y), 6.2, pal.peach);
                        ui.painter().text(Pos2::new(tx_x, r_rect.center().y), tx_align, tr(&lang, "btn.revert"), FontId::proportional(12.0), pal.peach);
                        if r_resp.on_hover_text("Discard all unsaved changes").clicked() {
                            self.revert_all();
                        }
                    });
                }

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.add_space(10.0);
                    let (foot_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
                    let (tx, align, gh_x) = if rtl {
                        (foot_rect.right() - 14.0, egui::Align2::RIGHT_CENTER, foot_rect.left() + 24.0)
                    } else {
                        (foot_rect.left() + 14.0, egui::Align2::LEFT_CENTER, foot_rect.right() - 24.0)
                    };
                    ui.painter().text(Pos2::new(tx, foot_rect.top() + 7.0), align, "F1 Settings · F2 Mods", FontId::proportional(10.5), pal.text_muted);
                    ui.painter().text(Pos2::new(tx, foot_rect.top() + 21.0), align, "F3 Stats · Alt+Enter", FontId::proportional(10.5), pal.text_muted);
                    ui.painter().text(Pos2::new(tx, foot_rect.top() + 36.0), align, format!("v{} · MiamiVice", env!("CARGO_PKG_VERSION")), FontId::proportional(11.0), pal.text_muted);

                    let gh_rect = Rect::from_center_size(Pos2::new(gh_x, foot_rect.center().y + 3.0), Vec2::splat(28.0));
                    let gh_resp = ui.allocate_rect(gh_rect, Sense::click());
                    if gh_resp.hovered() {
                        ui.painter().rect_filled(gh_rect, CornerRadius::same(6), pal.card_alt.gamma_multiply(0.8));
                    }
                    let gh_col = if gh_resp.hovered() { pal.text } else { pal.text_muted };
                    if let Some(tex) = &self.github_tex {
                        ui.painter().image(tex.id(), Rect::from_center_size(gh_rect.center(), Vec2::splat(20.0)), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), gh_col);
                    }
                    if gh_resp.on_hover_text(format!("GitHub Repository\n{GITHUB_REPO_URL}")).clicked() {
                        open_url(GITHUB_REPO_URL);
                    }
                });
            });
        target_w
    }

    /// Renders a compact bottom-corner progress overlay whenever a background job runs on another tab.
    fn draw_mini_progress_overlay(&mut self, ctx: &egui::Context, pal: &Palette, rtl: bool) {
        if self.tab == Tab::Home || (self.tab == Tab::Performance && self.perf_subtab == 0) {
            return;
        }
        let mods_busy = crate::ui_mods::is_busy();
        let (st_busy, st_paused, st_task, st_prog, st_status) = {
            let st = self.worker.lock().unwrap_or_else(|e| e.into_inner());
            (st.busy, st.paused, st.active_task, st.progress, st.status.clone())
        };
        let worker_active = (st_busy || st_paused) && st_task != ActiveTask::GameRunning;
        let demo_active = self.demo_progress.is_some();
        if !worker_active && !mods_busy && !demo_active {
            return;
        }

        let target_pct = if worker_active {
            st_prog
        } else if mods_busy {
            0.35 + 0.25 * ((self.frame_tick as f32 * 0.08).sin() * 0.5 + 0.5)
        } else {
            self.demo_progress.unwrap_or(0.0)
        };
        if worker_active || demo_active {
            if (self.ui_progress - target_pct).abs() > 0.002 {
                self.ui_progress += (target_pct - self.ui_progress) * 0.18;
            } else {
                self.ui_progress = target_pct;
            }
        }
        let pct = if mods_busy { target_pct } else { self.ui_progress.clamp(0.0, 1.0) };
        if !st_paused && (worker_active || mods_busy) {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        let label = if worker_active {
            st_status
        } else if mods_busy {
            "Mod operation in progress...".to_owned()
        } else {
            "Compiling shaders & preloading PSOs...".to_owned()
        };

        let anchor = if rtl { egui::Align2::LEFT_BOTTOM } else { egui::Align2::RIGHT_BOTTOM };
        let x_off = if rtl { 18.0 } else { -18.0 };
        let y_off = if !self.status_toast.is_empty() { -64.0 } else { -16.0 };

        let mut jump_to = None;
        egui::Area::new(egui::Id::new("mini_progress_overlay"))
            .order(egui::Order::Foreground)
            .anchor(anchor, Vec2::new(x_off, y_off))
            .show(ctx, |ui| {
                let card_w = 276.0_f32;
                let frame_resp = Frame::new()
                    .fill(pal.card.gamma_multiply(0.96))
                    .stroke(Stroke::new(1.1_f32, pal.cyan.gamma_multiply(0.75)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 9))
                    .show(ui, |ui| {
                        ui.set_width(card_w);
                        ui.horizontal(|ui| {
                            let pct_int = (pct * 100.0).round() as u32;
                            let show_txt = if mods_busy && !worker_active {
                                format!("Mods · {label}")
                            } else {
                                format!("{pct_int}% · {label}")
                            };
                            ui.add(
                                egui::Label::new(RichText::new(show_txt).size(11.5).strong().color(pal.text))
                                    .truncate(),
                            );
                        });
                        ui.add_space(5.0);
                        let (bar_r, click_r) = ui.allocate_exact_size(Vec2::new(card_w, 7.0), Sense::click());
                        ui.painter().rect_filled(bar_r, CornerRadius::same(4), pal.bg_base.gamma_multiply(0.9));
                        let fill_w = (bar_r.width() * pct).max(if pct > 0.01 { 6.0 } else { 0.0 });
                        let fill_r = Rect::from_min_size(bar_r.min, Vec2::new(fill_w, bar_r.height()));
                        ui.painter().rect_filled(fill_r, CornerRadius::same(4), if st_paused { pal.peach } else { pal.cyan });
                        if click_r.clicked() {
                            jump_to = Some(if mods_busy { (Tab::Mods, 0) } else { (Tab::Performance, 0) });
                        }
                    });
                if frame_resp.response.interact(Sense::click()).on_hover_text("Open task view").clicked() {
                    jump_to = Some(if mods_busy { (Tab::Mods, 0) } else { (Tab::Performance, 0) });
                }
            });
        if let Some((tab, sub)) = jump_to {
            self.select_tab(tab);
            if tab == Tab::Performance {
                self.perf_subtab = sub;
            }
        }
    }

    /// Paints faded tropical palm silhouettes over non-Home panels.
    fn paint_palms_backdrop(&self, ui: &egui::Ui, rect: Rect, pal: &Palette, alpha_u8: u8) {
        if let Some(tex) = &self.palms_tex {
            let tint = if pal.dark {
                Color32::from_rgba_unmultiplied(230, 175, 255, alpha_u8)
            } else {
                Color32::from_rgba_unmultiplied(150, 75, 130, alpha_u8)
            };
            let tex_sz = tex.size_vec2();
            let scale = (rect.width() / tex_sz.x).max(rect.height() / tex_sz.y);
            ui.painter().image(
                tex.id(),
                Rect::from_center_size(rect.center(), tex_sz * scale),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                tint,
            );
        }
    }
}

impl eframe::App for MiamiViceApp {
    /// Drives background worker polling, layout rendering, interactive tour, and screenshot export.
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame_tick = self.frame_tick.wrapping_add(1);
        // Preview runs only (`MIVC_PREVIEW_STATE`): `MIVC_PREVIEW_SHOT=<file.png>` saves the window once it has
        // settled, then closes it (screenshot review of every page and theme).
        if let Ok(path) = std::env::var("MIVC_PREVIEW_SHOT")
            && std::env::var_os("MIVC_PREVIEW_STATE").is_some()
        {
            if self.frame_tick == 45 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            let shot = ctx.input(|i| {
                i.raw.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(img) = shot {
                let [w, h] = img.size;
                let px: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                let _ = image::save_buffer(&path, &px, w as u32, h as u32, image::ColorType::Rgba8);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint();
        }
        let pal = self.palette();
        if self.last_dark_applied != Some(self.cfg.dark_mode) {
            apply_vice_theme(ctx, &pal);
            self.last_dark_applied = Some(self.cfg.dark_mode);
        }

        if self.last_pad_poll.elapsed() > Duration::from_millis(1500) {
            let new_det = detect_connected_controller();
            if new_det != self.detected_controller {
                self.detected_controller = new_det;
                if self.controller_auto_follow {
                    if new_det != ControllerLayout::KeyboardMouse {
                        self.controller_layout = new_det;
                        if self.tab == Tab::Controls {
                            self.ctrl_subtab = 0;
                        }
                    } else if self.tab == Tab::Controls {
                        self.ctrl_subtab = 1;
                    }
                }
            }
            self.last_pad_poll = Instant::now();
        }
        if let Some(until) = self.toast_until {
            let now = Instant::now();
            if now >= until {
                self.status_toast.clear();
                self.toast_until = None;
            } else {
                ctx.request_repaint_after(until.saturating_duration_since(now));
            }
        }

        if crate::tray::take_exit_requested() {
            self.force_exit = true;
            crate::tray::hide_tray_icon();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if crate::tray::take_restore_requested() {
            crate::tray::hide_tray_icon();
            self.tray_anim = Some(TrayAnim::Restoring(Instant::now()));
        }
        if self.cfg.minimize_to_tray
            && !self.force_exit
            && ctx.input(|i| i.viewport().close_requested())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.tray_anim.is_none() {
                self.tray_anim = Some(TrayAnim::Hiding(Instant::now()));
            }
        }

        let (stats_dirty, pending_toast, clear_pending, finished_fp, launch_ready) = {
            let mut st = self.worker.lock().unwrap_or_else(|e| e.into_inner());
            let d = st.stats_dirty;
            st.stats_dirty = false;
            let tp = st.toast_pending.take();
            let cp = st.clear_pending_shader_task;
            st.clear_pending_shader_task = false;
            let fp = st.finished_shader_fingerprint.take();
            let lr = st.launch_ready;
            st.launch_ready = false;
            if st.busy && !st.paused {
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
                self.minimize_after_launch(ctx);
            }
        }
        if let Some(msg) = pending_toast {
            self.set_toast(msg);
        }
        if stats_dirty {
            self.refresh_cache_stats();
        }
        self.fs_watcher.sync_paths(&self.cfg.runtime_dir, &self.cfg.cache_root, &self.cfg.data_root, &self.cfg.game_exe);
        let fs_dirty = self.fs_watcher.take_dirty();
        if fs_dirty.sdks {
            crate::sdks::invalidate_inspection_cache();
            crate::sdks::spawn_sdk_update_check(self.cfg.runtime_dir.clone(), Arc::clone(&self.sdk_updates));
        }
        if fs_dirty.mods {
            crate::modcatalog::invalidate_inspection_cache();
            self.external_mods = scan_external_mods(&self.cfg.runtime_dir);
            crate::modcatalog::spawn_mod_local_check(self.cfg.runtime_dir.clone(), Arc::clone(&self.mod_updates));
        }
        if fs_dirty.saves && !self.save_draft.loading {
            self.refresh_saves();
        }
        if fs_dirty.caches {
            self.last_cache_poll = Instant::now() - Duration::from_secs(10);
            self.poll_live_cache_stats(ctx);
        }
        if fs_dirty.game {
            self.game_val = validate_game_path(&self.cfg.game_exe);
        }
        if fs_dirty.runtime {
            self.runtime_info = crate::file_track::inspect_runtime_binary(&runtime_exe_path(&self.cfg));
        }
        if matches!(self.tab, Tab::Performance | Tab::Home) || self.game_running() {
            self.poll_live_cache_stats(ctx);
        }
        crate::updater::tick_periodic_check(&self.updater, ctx);
        if self.tab == Tab::Home && !self.bg_raw_frames.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }

        crate::i18n::set_language(&self.cfg.launcher_language);
        let rtl = is_rtl(&self.cfg.launcher_language);
        let show_ps = self.show_ps_controls();
        handle_borderless_resize(ctx);
        self.draw_merged_topbar(ctx, &pal, rtl);
        let sidebar_width = self.draw_sidebar_animated(ctx, &pal, rtl);

        egui::CentralPanel::default()
            .frame(Frame::new().fill(pal.bg_base).inner_margin(Margin::same(0)))
            .show(ctx, |ui| {
                if self.tab == Tab::Home {
                    let bg_tex = self.current_bg_tex().cloned();
                    let heap_now = self.nv_heap.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    let act = draw_home_panel(
                        ctx,
                        ui,
                        &pal,
                        &mut self.cfg,
                        &self.saved_cfg,
                        rtl,
                        &self.hw,
                        &heap_now,
                        &self.worker,
                        &self.updater,
                        bg_tex.as_ref(),
                        self.tommy_tex.as_ref(),
                        self.frame_tick,
                        self.demo_progress,
                        &mut self.ui_progress,
                        &mut self.quick_popup_open,
                        &mut self.upd_notes_expanded,
                        &mut self.preflight_expanded,
                        &mut self.preflight_dismissed,
                        &self.status_toast,
                        &mut self.tour_anchors,
                    );
                    if let Some(msg) = act.toast {
                        self.set_toast(msg);
                    }
                    if act.fix_heap {
                        crate::nvheap::spawn_fix(runtime_exe_path(&self.cfg), self.nv_heap.clone());
                    }
                    if act.refresh_cache {
                        self.refresh_cache_stats();
                    }
                    if act.refresh_game {
                        self.hw.refresh_drive(&self.cfg.game_exe);
                        self.game_val = validate_game_path(&self.cfg.game_exe);
                    }
                    if act.resume_pending {
                        self.resume_pending_shader_task();
                    }
                    if let Some((tid, ven)) = act.start_shader_task {
                        self.start_shader_task(tid, ven);
                    }
                    if act.save_requested {
                        self.save_with_feedback();
                    } else if act.revert_requested {
                        self.revert_all();
                    }
                    if act.close_or_tray_requested {
                        self.minimize_after_launch(ctx);
                    }
                } else {
                    let full = ui.max_rect();
                    ui.set_clip_rect(full);
                    self.paint_palms_backdrop(ui, full, &pal, if pal.dark { 24 } else { 18 });
                    Frame::new().inner_margin(Margin::symmetric(24, 18)).show(ui, |ui| {
                        let header_title = self.tab.localized_title(&self.cfg.launcher_language);
                        if rtl {
                            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                                ui.label(RichText::new(header_title).size(22.0).strong().color(pal.text));
                            });
                        } else {
                            ui.label(RichText::new(header_title).size(22.0).strong().color(pal.text));
                        }
                        let sub = self.tab.subtitle();
                        if !sub.is_empty() {
                            let tr_sub = crate::i18n::translate_ui(sub);
                            if rtl {
                                ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                                    ui.label(RichText::new(tr_sub).size(12.5).color(pal.text_muted));
                                });
                            } else {
                                ui.label(RichText::new(tr_sub).size(12.5).color(pal.text_muted));
                            }
                        }
                        ui.add_space(12.0);
                        let mut scroll = ScrollArea::vertical().id_salt("main_scroll");
                        if std::env::var("MIVC_PREVIEW_STATE").or_else(|_| std::env::var("MIAMIVICE_PREVIEW_STATE")).as_deref() == Ok("saves_editor") {
                            scroll = scroll.vertical_scroll_offset(265.0);
                        }
                        scroll.show(ui, |ui| {
                            let mut do_save = false;
                            let mut do_revert = false;
                            let mut toast_msg = None;
                            match self.tab {
                                Tab::Home => {}
                                Tab::Graphics => {
                                    if self.game_running() {
                                        crate::theme::helper_text(ui, &pal, SETTINGS_WHILE_RUNNING_NOTE);
                                    }
                                    draw_graphics_panel(
                                        ui,
                                        &pal,
                                        &mut self.cfg,
                                        &self.saved_cfg,
                                        &self.hw,
                                        &mut self.gfx_subtab,
                                        &mut self.gfx_focus_key,
                                        &mut self.tour_anchors,
                                        &mut do_save,
                                        &mut do_revert,
                                        &mut toast_msg,
                                    )
                                }
                                Tab::Performance => {
                                    if self.game_running() {
                                        crate::theme::helper_text(ui, &pal, SETTINGS_WHILE_RUNNING_NOTE);
                                    }
                                    let mut start_task = None;
                                    draw_performance_panel(
                                        ui,
                                        &pal,
                                        &mut self.cfg,
                                        &self.saved_cfg,
                                        &mut self.hw,
                                        &self.nvidia_stats,
                                        &self.amd_stats,
                                        &self.worker,
                                        &self.sdk_updates,
                                        self.fs_watcher.is_active(),
                                        self.tommy_tex.as_ref(),
                                        self.frame_tick,
                                        self.demo_progress,
                                        &mut self.ui_progress,
                                        &mut self.perf_subtab,
                                        &mut self.perf_focus_key,
                                        &mut self.tour_anchors,
                                        &mut do_save,
                                        &mut do_revert,
                                        &mut start_task,
                                        &mut toast_msg,
                                    );
                                    if let Some((tid, ven)) = start_task {
                                        self.start_shader_task(tid, ven);
                                    }
                                }
                                Tab::Game => {
                                    let (mut rg, mut rc, mut rs) = (false, false, false);
                                    let heap_now = self.nv_heap.lock().unwrap_or_else(|e| e.into_inner()).clone();
                                    let mut fix_heap = false;
                                    draw_game_panel(
                                        ui,
                                        &pal,
                                        &mut self.cfg,
                                        &self.hw,
                                        &self.game_val,
                                        &self.runtime_info,
                                        &heap_now,
                                        &mut fix_heap,
                                        &mut self.tour_anchors,
                                        &mut rg,
                                        &mut rc,
                                        &mut rs,
                                        &mut do_save,
                                        &mut toast_msg,
                                    );
                                    if fix_heap {
                                        crate::nvheap::spawn_fix(runtime_exe_path(&self.cfg), self.nv_heap.clone());
                                    }
                                    if rg { self.refresh_game_validation(); }
                                    if rc { self.refresh_cache_stats(); }
                                    if rs { self.refresh_saves(); }
                                }
                                Tab::Controls => draw_controls_panel(
                                    ui,
                                    &pal,
                                    &mut self.cfg,
                                    &self.saved_cfg,
                                    &mut self.bind_context,
                                    &mut self.ctrl_subtab,
                                    &mut self.controller_layout,
                                    self.detected_controller,
                                    show_ps,
                                    &mut self.controller_auto_follow,
                                    &self.ctrl_tex,
                                    &mut self.selected_pad_btn,
                                    &mut self.capturing_bind,
                                    &mut do_save,
                                    &mut do_revert,
                                    &mut toast_msg,
                                ),
                                Tab::Saves => {
                                    self.poll_save_job();
                                    let (mut r_ins, mut r_app, mut r_ref) = (false, false, false);
                                    let game_running = self.game_running();
                                    draw_saves_panel(
                                        ui,
                                        &pal,
                                        &self.cfg,
                                        &self.save_inv,
                                        &mut self.selected_save_idx,
                                        &mut self.save_draft,
                                        &self.crim_tex,
                                        &self.love_tex,
                                        &mut r_ins,
                                        &mut r_app,
                                        &mut r_ref,
                                        &mut toast_msg,
                                        game_running,
                                    );
                                    if r_ins { self.start_inspect_selected_save(ui.ctx()); }
                                    if r_app { self.start_apply_selected_save(ui.ctx()); }
                                    if r_ref { self.refresh_saves(); }
                                }
                                Tab::Mods => draw_mods_panel(
                                    ui,
                                    &pal,
                                    &mut self.cfg,
                                    &self.hw,
                                    &mut self.external_mods,
                                    &self.mod_updates,
                                    self.fs_watcher.is_active(),
                                    &mut self.mods_focus_key,
                                    &mut do_save,
                                    &mut toast_msg,
                                ),
                                Tab::Advanced => {
                                    let mut replay = false;
                                    draw_others_panel(
                                        ui,
                                        &pal,
                                        &mut self.cfg,
                                        &self.saved_cfg,
                                        &self.hw,
                                        &self.nvidia_stats,
                                        &self.amd_stats,
                                        &self.worker,
                                        &self.updater,
                                        &mut self.diag_expanded,
                                        &mut replay,
                                        &mut do_save,
                                        &mut do_revert,
                                        &mut toast_msg,
                                    );
                                    if replay {
                                        self.tour_step = 0;
                                        self.tour_open = true;
                                    }
                                }
                            }
                            if do_save {
                                self.save_with_feedback();
                            } else if do_revert {
                                self.revert_all();
                            } else if let Some(msg) = toast_msg {
                                self.set_toast(msg);
                            }
                            ui.add_space(14.0);
                        });
                    });
                }
            });

        self.draw_mini_progress_overlay(ctx, &pal, rtl);
        crate::download::draw_cards(ctx, &pal, rtl);
        crate::sdks::tick_auto_update(&self.cfg, &self.worker, &self.sdk_updates);

        if self.tab != Tab::Home && !self.status_toast.is_empty() {
            let sr = ctx.screen_rect();
            let toast_anchor = if rtl { egui::Align2::LEFT_BOTTOM } else { egui::Align2::RIGHT_BOTTOM };
            let toast_off = if rtl { Vec2::new(18.0, -16.0) } else { Vec2::new(-18.0, -16.0) };
            egui::Area::new(egui::Id::new("global_toast_pill"))
                .order(egui::Order::Foreground)
                .anchor(toast_anchor, toast_off)
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(pal.card.gamma_multiply(0.96))
                        .stroke(Stroke::new(1.2_f32, pal.pink))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.set_max_width((sr.width() - 80.0).max(200.0));
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&self.status_toast).size(12.5).color(if pal.dark { pal.peach } else { pal.text }));
                                if ui.small_button("X").on_hover_text(tr(&self.cfg.launcher_language, "download.dismiss")).clicked() {
                                    self.status_toast.clear();
                                    self.toast_until = None;
                                }
                            });
                        });
                });
        }

        let screen_rect = ctx.screen_rect();
        let handle_x = if rtl {
            (screen_rect.right() - sidebar_width - 15.0).max(0.0)
        } else {
            (sidebar_width - 1.0).max(0.0)
        };
        let handle_y = (screen_rect.center().y + 18.0 - 28.0).max(52.0);
        egui::Area::new(egui::Id::new("sidebar_edge_handle"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(handle_x, handle_y))
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(16.0, 56.0), Sense::click());
                let bg = if resp.hovered() { pal.card_alt } else { pal.card };
                let rim = if resp.hovered() { pal.pink } else { pal.border.gamma_multiply(0.8) };
                let cr = if rtl {
                    CornerRadius { nw: 5, sw: 5, ne: 0, se: 0 }
                } else {
                    CornerRadius { nw: 0, sw: 0, ne: 5, se: 5 }
                };
                ui.painter().rect(rect, cr, bg, Stroke::new(1.0_f32, rim), egui::StrokeKind::Inside);
                let cx = rect.center().x;
                let cy = rect.center().y;
                let base_dx = if self.cfg.sidebar_open { -2.5 } else { 2.5 };
                let dx = if rtl { -base_dx } else { base_dx };
                let st = Stroke::new(1.8_f32, if resp.hovered() { pal.pink } else { pal.text });
                ui.painter().line_segment([Pos2::new(cx - dx, cy - 5.5), Pos2::new(cx + dx, cy)], st);
                ui.painter().line_segment([Pos2::new(cx + dx, cy), Pos2::new(cx - dx, cy + 5.5)], st);
                if resp.on_hover_text(if self.cfg.sidebar_open { "Collapse sidebar" } else { "Expand sidebar" }).clicked() {
                    self.cfg.sidebar_open = !self.cfg.sidebar_open;
                    self.saved_cfg.sidebar_open = self.cfg.sidebar_open;
                    let _ = self.cfg.save_json_only();
                }
            });

        if self.tour_open {
            match draw_interactive_tour(
                ctx,
                &self.tour_anchors,
                self.tab.index(),
                &mut self.tour_step,
                &mut self.tour_dont_show,
            ) {
                TourAction::None => {}
                TourAction::SyncTab(idx) => self.select_tab(Tab::from_index(idx)),
                TourAction::Close { persist_dont_show } => {
                    self.tour_open = false;
                    if persist_dont_show {
                        self.cfg.tour_dismissed = true;
                        let _ = self.cfg.save_json_only();
                    }
                }
            }
        }

        if let Some(anim) = self.tray_anim {
            let sr = ctx.screen_rect();
            let dur = 0.22_f32;
            let (raw_t, hiding) = match anim {
                TrayAnim::Hiding(st) => ((st.elapsed().as_secs_f32() / dur).clamp(0.0, 1.0), true),
                TrayAnim::Restoring(st) => ((st.elapsed().as_secs_f32() / dur).clamp(0.0, 1.0), false),
            };
            let ease = if hiding {
                raw_t * raw_t * (3.0 - 2.0 * raw_t)
            } else {
                1.0 - (1.0 - raw_t).powi(3)
            };
            let veil_alpha = if hiding { ease } else { 1.0 - ease };
            let scale = if hiding { 1.0 - 0.14 * ease } else { 0.86 + 0.14 * ease };
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("tray_anim_veil")));
            let bg = if pal.dark { Color32::from_rgb(16, 8, 30) } else { pal.bg_base };
            painter.rect_filled(sr, CornerRadius::ZERO, bg.gamma_multiply(veil_alpha * 0.78));
            let shrunk = Rect::from_center_size(sr.center(), sr.size() * scale);
            painter.rect_stroke(
                shrunk,
                CornerRadius::same(12),
                Stroke::new(2.0_f32, pal.cyan.gamma_multiply(if hiding { 1.0 - ease * 0.3 } else { 1.0 - ease })),
                egui::StrokeKind::Inside,
            );
            ctx.request_repaint();
            if raw_t >= 1.0 {
                self.tray_anim = None;
                if hiding {
                    crate::tray::show_tray_icon(ctx);
                    crate::tray::hide_main_window();
                }
            }
        }

        self.refresh_dirty();

        if let Ok(shot_path) = std::env::var("MIVC_SCREENSHOT").or_else(|_| std::env::var("MIAMIVICE_SCREENSHOT")) {
            let captured = ctx.input(|i| {
                i.events.iter().find_map(|ev| match ev {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(img) = captured {
                let raw: Vec<u8> = img.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b(), c.a()]).collect();
                let _ = image::save_buffer(&shot_path, &raw, img.width() as u32, img.height() as u32, image::ColorType::Rgba8);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if self.frame_tick == 12 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            } else if self.frame_tick < 25 {
                ctx.request_repaint();
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        crate::tray::hide_tray_icon();
        terminate_worker_on_exit(&self.worker);
    }
}

// --- Window Chrome & Icon Primitives ---
#[derive(Clone, Copy, PartialEq, Eq)]
enum WinBtnKind {
    Minimize,
    Maximize,
    Close,
}

/// Renders a borderless titlebar window control strictly centered at `rect.center().y`.
fn center_win_btn(
    ui: &egui::Ui,
    pal: &Palette,
    rect: Rect,
    id: &str,
    kind: WinBtnKind,
    tip: &str,
) -> bool {
    let resp = ui.interact(rect, ui.id().with(id), Sense::click());
    let bg = if resp.hovered() {
        if kind == WinBtnKind::Close { pal.coral } else { pal.card_alt.gamma_multiply(0.85) }
    } else {
        Color32::TRANSPARENT
    };
    let fg = if resp.hovered() && kind == WinBtnKind::Close { Color32::WHITE } else { pal.text };
    ui.painter().rect_filled(rect, CornerRadius::same(5), bg);
    let c = rect.center();
    let st = Stroke::new(1.5_f32, fg);
    match kind {
        WinBtnKind::Minimize => {
            ui.painter().line_segment([Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x + 5.0, c.y)], st);
        }
        WinBtnKind::Maximize => {
            ui.painter().rect_stroke(Rect::from_center_size(c, Vec2::splat(9.0)), CornerRadius::same(2), st, egui::StrokeKind::Inside);
        }
        WinBtnKind::Close => {
            ui.painter().line_segment([Pos2::new(c.x - 4.0, c.y - 4.0), Pos2::new(c.x + 4.0, c.y + 4.0)], st);
            ui.painter().line_segment([Pos2::new(c.x + 4.0, c.y - 4.0), Pos2::new(c.x - 4.0, c.y + 4.0)], st);
        }
    }
    resp.on_hover_text(tip).clicked()
}

/// Paints the dark-mode moon glyph inside the header theme switcher.
fn paint_moon_icon(painter: &egui::Painter, c: Pos2, r: f32, col: Color32, cutout_bg: Color32) {
    painter.circle_filled(c, r, col);
    painter.circle_filled(Pos2::new(c.x + r * 0.45, c.y - r * 0.35), r * 0.82, cutout_bg);
}

/// Paints the light-mode sun glyph inside the header theme switcher.
fn paint_sun_icon(painter: &egui::Painter, c: Pos2, r: f32, col: Color32) {
    painter.circle_filled(c, r * 0.52, col);
    let st = Stroke::new(1.5_f32, col);
    for k in 0..8 {
        let a = (k as f32) * std::f32::consts::FRAC_PI_4;
        painter.line_segment(
            [Pos2::new(c.x + a.cos() * (r * 0.72), c.y + a.sin() * (r * 0.72)), Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r)],
            st,
        );
    }
}

/// Enables 8-way edge and corner resizing for the frameless desktop window.
fn handle_borderless_resize(ctx: &egui::Context) {
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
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

/// Serializes launcher settings with ephemeral UI chrome normalized so sidebar/theme toggles stay clean.
fn dirty_snapshot(cfg: &LauncherConfig) -> String {
    let mut norm = cfg.clone();
    norm.dark_mode = false;
    norm.sidebar_open = false;
    norm.tour_dismissed = false;
    norm.log_panel_height = 0.0;
    norm.pending_shader_task.clear();
    serde_json::to_string(&norm).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::dirty_snapshot;
    use crate::config::LauncherConfig;

    #[test]
    fn ui_chrome_changes_do_not_dirty_saved_snapshot() {
        let a = LauncherConfig::default();
        let mut b = a.clone();
        b.sidebar_open = !a.sidebar_open;
        b.dark_mode = !a.dark_mode;
        b.tour_dismissed = !a.tour_dismissed;
        b.log_panel_height = 420.0;
        b.pending_shader_task = "warm_active".into();
        assert_eq!(dirty_snapshot(&a), dirty_snapshot(&b));

        b.shadow_quality = 1;
        assert_ne!(dirty_snapshot(&a), dirty_snapshot(&b));
    }
}
