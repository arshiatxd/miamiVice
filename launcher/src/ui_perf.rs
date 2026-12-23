use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, Ui, Vec2,
};

use crate::i18n::tr;
use crate::config::{LauncherConfig, VendorCacheMode};
use crate::descriptions::describe_setting;
use crate::gpu::{
    CACHE_FREE_FLOOR_GB, CacheFree, DriveInfo, GpuVendor, HardwareInfo, STORE_CAP_STEPS_GB, cache_free_status,
    detect_storage_type, drive_space_gb, recommended_store_cap_gb, scan_fixed_drives,
};
use crate::runner::{
    CacheStats, LayoutStatus, LoadTime, WorkerState, effective_compiler_exe, effective_compiler_target,
    ActiveTask, UnpackArchive, launcher_cache_dir, load_time_summary, open_folder, read_layout_status, read_load_times,
    scan_unpack_archives, spawn_hdd_layout, spawn_zlib_unpack, unpack_summary,
    spawn_preload, stop_worker_process,
};
use crate::sdks::{
    CATALOG as SDK_CATALOG, SdkInspection, SdkIntegrity, SdkSection, SdkStatus, SdkUpdateState,
    inspect_all_cached, invalidate_inspection_cache, remove_sdk, spawn_install_core_sdks,
    spawn_install_sdk, spawn_sdk_online_check, spawn_sdk_update_check,
};
use crate::theme::{
    Palette, console_section_label, console_segmented_row, console_select_row,
    console_subtabs_with_actions, console_toggle_row, draw_task_action_icons, primary_btn,
    rounded_card, save_apply_btn, soft_btn, stat_tile,
};
use crate::tour::TourAnchors;

// --- Progress Bar Renderer ---
/// Draws the Tommy scooter progress bar with moving sheen shown strictly while running.
pub fn draw_tommy_progress(
    ui: &Ui,
    pal: &Palette,
    tommy_tex: Option<&TextureHandle>,
    frame_tick: u32,
    area: Rect,
    pct: f32,
    status: &str,
    active: bool,
) -> f32 {
    let clamped = pct.clamp(0.0, 1.0);
    let pct_int = (clamped * 100.0).round() as u32;

    ui.painter().text(
        Pos2::new(area.left() + 2.0, area.top() + 8.0),
        egui::Align2::LEFT_CENTER,
        status,
        egui::FontId::proportional(12.5),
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

    let aspect = tommy_tex.map_or(1.06, |t| t.size()[0] as f32 / (t.size()[1].max(1) as f32));
    let rider_h = 42.0;
    let rider_w = rider_h * aspect;
    let rider_left = track.left() + 2.0 + clamped * (track.width() - rider_w - 4.0).max(0.0);
    let fill_right = if clamped > 0.0 {
        (rider_left + rider_w * 0.50).clamp(track.left() + 8.0, track.right() - 1.0)
    } else {
        track.left() + 1.0
    };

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

        if active && clamped > 0.001 && clamped < 0.999 {
            let pulse_x = ((frame_tick % 120) as f32 / 120.0) * fill_rect.width();
            let sheen = Rect::from_center_size(
                Pos2::new(fill_rect.left() + pulse_x, fill_rect.center().y),
                Vec2::new(34.0, track_h),
            );
            clip.rect_filled(sheen, 0.0, Color32::from_rgba_unmultiplied(255, 255, 255, 36));
        }
    }

    if let Some(tex) = tommy_tex {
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

    ui.painter().text(
        Pos2::new(track.right() + 10.0, track.center().y),
        egui::Align2::LEFT_CENTER,
        format!("{pct_int}%"),
        egui::FontId::proportional(13.5),
        pal.peach,
    );
    track.center().y
}

// --- Performance Panel ---
/// Renders the console-style Performance, Shader/PSO Compiler, Streaming, and SDK tabs.
pub fn draw_performance_panel(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    saved_cfg: &LauncherConfig,
    hw: &mut HardwareInfo,
    nvidia_stats: &CacheStats,
    amd_stats: &CacheStats,
    worker: &Arc<Mutex<WorkerState>>,
    sdk_updates: &Arc<Mutex<SdkUpdateState>>,
    live_watch: bool,
    tommy_tex: Option<&TextureHandle>,
    frame_tick: u32,
    demo_progress: Option<f32>,
    ui_progress: &mut f32,
    sub_tab: &mut usize,
    focus_key: &mut String,
    anchors: &mut TourAnchors,
    on_save_apply: &mut bool,
    on_revert: &mut bool,
    on_start_task: &mut Option<(&'static str, GpuVendor)>,
    toast_out: &mut Option<String>,
) {
    let sdk_update_count = sdk_updates
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .notices
        .len();
    let has_perf_changes = cfg.dstorage_hdd_io != saved_cfg.dstorage_hdd_io
        || cfg.dstorage_staging_mb != saved_cfg.dstorage_staging_mb
        || cfg.hdd_prefetch != saved_cfg.hdd_prefetch
        || cfg.pipeline_workers != saved_cfg.pipeline_workers
        || cfg.keep_drawn_pipelines != saved_cfg.keep_drawn_pipelines
        || cfg.pipeline_ram_floor_mb != saved_cfg.pipeline_ram_floor_mb
        || cfg.pipeline_smooth != saved_cfg.pipeline_smooth
        || cfg.vendor_cache_mode != saved_cfg.vendor_cache_mode
        || cfg.pipeline_binary_cache != saved_cfg.pipeline_binary_cache
        || cfg.preload_before_launch != saved_cfg.preload_before_launch
        || cfg.skip_startup_pipeline_hold != saved_cfg.skip_startup_pipeline_hold
        || cfg.stream_budget_mb != saved_cfg.stream_budget_mb
        || cfg.kept_mips_mb != saved_cfg.kept_mips_mb
        || cfg.texture_store_cap_gb != saved_cfg.texture_store_cap_gb
        || cfg.hdd_layout_enabled != saved_cfg.hdd_layout_enabled
        || cfg.zlib_unpack_enabled != saved_cfg.zlib_unpack_enabled
        || cfg.ssd_shaders_enabled != saved_cfg.ssd_shaders_enabled
        || cfg.pipelines_on_ssd != saved_cfg.pipelines_on_ssd
        || cfg.sdk_auto_update != saved_cfg.sdk_auto_update
        || cfg.sdk_auto_update_ids != saved_cfg.sdk_auto_update_ids;

    rounded_card(ui, pal, |ui| {
        let sdk_tab_label = if sdk_update_count > 0 {
            format!("UPSCALER SDKS ({sdk_update_count})")
        } else {
            "UPSCALER SDKS".to_owned()
        };
        let is_streaming = *sub_tab == 1;
        let mut actions_w = 122.0_f32;
        if has_perf_changes {
            actions_w += 96.0;
        }
        if is_streaming {
            actions_w += 122.0;
        }
        console_subtabs_with_actions(
            ui,
            pal,
            &["COMPILER & CACHES", "STREAMING & THREADS", &sdk_tab_label],
            sub_tab,
            actions_w,
            |ui| {
                if ui.add(save_apply_btn(pal)).clicked() {
                    *on_save_apply = true;
                }
                if has_perf_changes
                    && ui
                        .add(soft_btn("↺ Revert", pal))
                        .on_hover_text(crate::i18n::translate_ui("Discard unsaved Performance & Streaming changes and restore saved values."))
                        .clicked()
                {
                    *on_revert = true;
                }
                if is_streaming
                    && ui
                        .add(primary_btn("Auto-Optimize", pal))
                        .on_hover_text(crate::i18n::translate_ui("Tunes DirectStorage HDD/NVMe I/O, staging memory, texture budget, and PSO workers for your active Game and Cache folders."))
                        .clicked()
                {
                    hw.refresh_drive(&cfg.game_exe);
                    *toast_out = Some(cfg.apply_streaming_auto_optimize(hw));
                }
            },
        );

        ui.add_space(10.0);
        match *sub_tab {
            0 => draw_compiler_subtab(
                ui,
                pal,
                cfg,
                hw,
                nvidia_stats,
                amd_stats,
                worker,
                tommy_tex,
                frame_tick,
                demo_progress,
                ui_progress,
                anchors,
                on_start_task,
            ),
            1 => draw_streaming_subtab(ui, pal, cfg, hw, worker, focus_key),
            _ => draw_sdk_subtab(ui, pal, cfg, hw, worker, sdk_updates, live_watch, toast_out),
        }
    });
}

/// Renders the merged shader compiler, PSO warmup actions, ETA progress bar, and vendor caches.
fn draw_compiler_subtab(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    nvidia_stats: &CacheStats,
    amd_stats: &CacheStats,
    worker: &Arc<Mutex<WorkerState>>,
    tommy_tex: Option<&TextureHandle>,
    frame_tick: u32,
    demo_progress: Option<f32>,
    ui_progress: &mut f32,
    anchors: &mut TourAnchors,
    on_start_task: &mut Option<(&'static str, GpuVendor)>,
) {
    let busy = worker.lock().unwrap_or_else(|e| e.into_inner()).busy;
    let active_vendor = cfg.effective_vendor(hw);
    let active_stats = if active_vendor == GpuVendor::Amd { amd_stats } else { nvidia_stats };

    let active_target = effective_compiler_target(cfg);
    let active_compiler = effective_compiler_exe(cfg);
    Frame::new()
        .fill(pal.card_alt.gamma_multiply(0.55))
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(crate::i18n::translate_ui("Project Folder:")).size(12.0).color(pal.text_muted));
                ui.label(RichText::new(active_target.display().to_string()).size(11.5).strong().color(pal.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !cfg.compiler_target_dir.is_empty() && ui.add(soft_btn("Use Active", pal)).clicked() {
                        cfg.compiler_target_dir.clear();
                    }
                    if ui.add(soft_btn("Browse Project...", pal)).clicked()
                        && let Some(dir) = rfd::FileDialog::new().set_title("Select Target Project Folder").pick_folder()
                    {
                        cfg.compiler_target_dir = dir.to_string_lossy().into_owned();
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new(crate::i18n::translate_ui("Compiler Engine:")).size(12.0).color(pal.text_muted));
                let comp_label = if cfg.compiler_exe_override.trim().is_empty() {
                    format!("MiamiVice Built-In ({})", active_compiler.file_name().unwrap_or_default().to_string_lossy())
                } else {
                    format!("Custom · {}", active_compiler.display())
                };
                ui.label(RichText::new(comp_label).size(11.5).color(pal.cyan));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !cfg.compiler_exe_override.is_empty() && ui.add(soft_btn("Reset Default", pal)).clicked() {
                        cfg.compiler_exe_override.clear();
                    }
                    if ui.add(soft_btn("Custom Engine...", pal)).clicked()
                        && let Some(f) = rfd::FileDialog::new().set_title("Select Compiler Binary").add_filter("Executable", &["exe"]).pick_file()
                    {
                        cfg.compiler_exe_override = f.to_string_lossy().into_owned();
                    }
                });
            });
        });
    ui.add_space(8.0);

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
        let full_lbl = format!("Compile All + Warm ({})", active_vendor.label());
        let full_btn = primary_btn(&full_lbl, pal).min_size(Vec2::new(190.0, 30.0));
        let full_resp = ui
            .add_enabled(!busy, full_btn)
            .on_hover_text(crate::i18n::translate_ui("Fetches missing Upscaler SDKs (DLSS / FSR), translates all shaders, and briefly opens the game in preload mode to load/warm GPU PSOs (auto-closes when done)."));
        anchors.perf_compile_btn = Some(full_resp.rect);
        if full_resp.clicked() {
            *on_start_task = Some(("preload", active_vendor));
        }
        if ui
            .add_enabled(!busy, soft_btn("Compile Shaders Only", pal))
            .on_hover_text(crate::i18n::translate_ui("Offline-only DXIL shader translation (never opens the game)."))
            .clicked()
        {
            *on_start_task = Some(("compile_only", active_vendor));
        }
        if ui
            .add_enabled(!busy, soft_btn("Warm Active PSOs", pal))
            .on_hover_text(crate::i18n::translate_ui("Briefly opens the game in preload mode to warm active D3D12 PSO pipelines (auto-closes when done)."))
            .clicked()
        {
            *on_start_task = Some(("warm_active", active_vendor));
        }
        if ui
            .add_enabled(!busy, soft_btn("Warm All PSOs", pal))
            .on_hover_text(crate::i18n::translate_ui("Briefly opens the game in preload mode to warm all recorded D3D12 PSO pipelines (auto-closes when done)."))
            .clicked()
        {
            *on_start_task = Some(("warm_all", active_vendor));
        }
    });
    ui.add_space(4.0);
    ui.label(
        RichText::new(crate::i18n::translate_ui("Note: PSO preloading/warming opens the game briefly to compile pipelines, then closes automatically."))
            .size(11.0)
            .color(pal.peach),
    );

    ui.add_space(6.0);
    let (st_busy, st_paused, st_prog, st_status) = {
        let st = worker.lock().unwrap_or_else(|e| e.into_inner());
        (st.busy, st.paused, st.progress, st.status.clone())
    };
    let target_pct = if st_busy { st_prog } else { demo_progress.unwrap_or(1.0) };
    if st_busy || demo_progress.is_some() {
        if (*ui_progress - target_pct).abs() > 0.002 {
            *ui_progress += (target_pct - *ui_progress) * 0.18;
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        } else {
            *ui_progress = target_pct;
        }
    }
    let show_pct = if st_busy || demo_progress.is_some() { *ui_progress } else { 1.0 };
    let show_controls = st_busy || demo_progress.is_some_and(|p| p > 0.0 && p < 0.999);
    let sheen_active = (st_busy && !st_paused) || (demo_progress.is_some_and(|p| p > 0.0 && p < 0.999) && !st_paused);
    let show_msg = if st_busy || st_paused {
        st_status.as_str()
    } else if demo_progress.is_some() {
        "Compiling shaders & auto-preloading PSO cache (ETA ~1m 40s)"
    } else {
        "Shader compiler idle · cache ready"
    };

    let bar_w = if show_controls { (ui.available_width() - 68.0).max(160.0) } else { ui.available_width() };
    let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 72.0), Sense::hover());
    let track_y = draw_tommy_progress(ui, pal, tommy_tex, frame_tick, bar_rect, show_pct, show_msg, sheen_active);
    if show_controls {
        let (p_click, c_click) = draw_task_action_icons(
            ui,
            pal,
            Pos2::new(bar_rect.right() + 24.0, track_y),
            Pos2::new(bar_rect.right() + 54.0, track_y),
            10.0,
            st_paused,
            st_busy,
        );
        if p_click {
            stop_worker_process(worker, true);
        }
        if c_click {
            stop_worker_process(worker, false);
        }
    }

    ui.add_space(10.0);
    ui.columns(2, |cols| {
        vendor_box(
            &mut cols[0],
            pal,
            "NVIDIA Cache (Wave32)",
            nvidia_stats,
            busy,
            pal.cyan,
            || spawn_preload(cfg.clone(), hw.clone(), GpuVendor::Nvidia, Arc::clone(worker)),
            || clear_vendor_cache(&Path::new(&cfg.cache_root).join("nvidia"), crate::runner::ssd_pipelines_dir(cfg, hw, GpuVendor::Nvidia), worker),
        );
        vendor_box(
            &mut cols[1],
            pal,
            "AMD Cache (Wave64)",
            amd_stats,
            busy,
            pal.peach,
            || spawn_preload(cfg.clone(), hw.clone(), GpuVendor::Amd, Arc::clone(worker)),
            || clear_vendor_cache(&Path::new(&cfg.cache_root).join("amd"), crate::runner::ssd_pipelines_dir(cfg, hw, GpuVendor::Amd), worker),
        );
    });

    ui.add_space(10.0);
    console_section_label(ui, pal, "Cache Drives");
    let (drives, _) = cached_drive_scan(&cfg.cache_root);
    let cache_letter = cfg.cache_root.trim().chars().next().map(|c| c.to_ascii_uppercase());
    if drives.is_empty() {
        ui.label(RichText::new(crate::i18n::translate_ui("No fixed drives found.")).size(11.5).color(pal.text_muted));
    }
    for d in &drives {
        let current = cache_letter == Some(d.letter);
        let status = cache_free_status(d.free_gb);
        let floor = match status {
            CacheFree::Paused => " · under the 6 GB floor, store writes pause",
            CacheFree::Low => " · close to the 6 GB floor",
            CacheFree::Ok => "",
        };
        let txt = format!(
            "{}: {} · {:.0} of {:.0} GB free · suggested store cap {} GB{}{floor}",
            d.letter,
            d.label,
            d.free_gb,
            d.total_gb,
            recommended_store_cap_gb(d.is_hdd, d.free_gb),
            if current { " · cache folder" } else { "" },
        );
        let col = match status {
            CacheFree::Paused => pal.pink,
            CacheFree::Low => pal.peach,
            CacheFree::Ok if current => pal.cyan,
            CacheFree::Ok => pal.text_muted,
        };
        ui.label(RichText::new(txt).size(11.5).color(col));
    }
    ui.label(
        RichText::new(crate::i18n::translate_ui("An SSD with the most free space suits the cache. The texture store stops writing on a drive with under 6 GB free."))
            .size(11.0)
            .color(pal.text_muted),
    );
}

/// Cache folder path, scan time, fixed drives and the cache drive's free space.
type DriveScan = (String, std::time::Instant, Vec<DriveInfo>, Option<f64>);

/// Drive scan reused for 30 seconds, or until the cache folder changes.
static DRIVE_SCAN_CACHE: Mutex<Option<DriveScan>> = Mutex::new(None);

fn cached_drive_scan(cache_root: &str) -> (Vec<DriveInfo>, Option<f64>) {
    let mut guard = DRIVE_SCAN_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((root, at, drives, free)) = guard.as_ref()
        && root.as_str() == cache_root
        && at.elapsed() < std::time::Duration::from_secs(30)
    {
        return (drives.clone(), *free);
    }
    let drives = scan_fixed_drives();
    let free = if cache_root.trim().is_empty() {
        None
    } else {
        drive_space_gb(cache_root).map(|(f, _)| f)
    };
    *guard = Some((cache_root.to_owned(), std::time::Instant::now(), drives.clone(), free));
    (drives, free)
}

/// Layout status and load times, read again every 2 seconds or after an action.
type LayoutScan = (std::path::PathBuf, std::time::Instant, LayoutStatus, Vec<LoadTime>);
static LAYOUT_STATUS_CACHE: Mutex<Option<LayoutScan>> = Mutex::new(None);

fn cached_layout_status(cache_dir: &Path) -> (LayoutStatus, Vec<LoadTime>) {
    let mut guard = LAYOUT_STATUS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((dir, at, s, t)) = guard.as_ref()
        && dir.as_path() == cache_dir
        && at.elapsed() < Duration::from_secs(2)
    {
        return (s.clone(), t.clone());
    }
    let s = read_layout_status(cache_dir);
    let t = read_load_times(cache_dir);
    *guard = Some((cache_dir.to_path_buf(), std::time::Instant::now(), s.clone(), t.clone()));
    (s, t)
}

fn layout_status_line(s: &LayoutStatus, pal: &Palette) -> (String, Color32) {
    let size = format!("{} MB in {} ranges from {} files", s.total_mb, s.ranges, s.files);
    match s.state.as_str() {
        "none" => (
            "No load recorded yet. Play once to the world with the HDD Sequential I/O Reader on.".into(),
            pal.text_muted,
        ),
        "recorded" => ("A load is recorded. Check Space shows what the layout needs.".into(), pal.text_muted),
        "planned" => {
            let short = s.note.contains("not enough space");
            (
                format!("{size}, {} MB to write. {}.", s.needed_mb, s.note),
                if short { pal.pink } else { pal.text },
            )
        }
        "building" | "partial" => (
            format!("Built {} of {} MB. Resume Build continues from the last checkpoint.", s.built_mb, s.total_mb),
            pal.peach,
        ),
        "built" | "checked" => (format!("{size}. {}. Used from the next start.", s.note), pal.cyan),
        "outdated" => (format!("{size}. {}.", s.note), pal.peach),
        "off" => ("Off after a failed hash check. Build again to use it.".into(), pal.pink),
        _ => (format!("Last action failed: {}.", s.note), pal.pink),
    }
}

/// Caches detected folder drive labels so Win32 storage queries only run when paths change.
static STREAMING_DRIVE_CACHE: Mutex<Option<(String, String, String, String, String, String)>> = Mutex::new(None);

fn cached_folder_drives(cfg: &LauncherConfig, hw: &HardwareInfo) -> (String, String, String) {
    let mut guard = STREAMING_DRIVE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((ref g_p, ref c_p, ref d_p, ref g_l, ref c_l, ref d_l)) = *guard
        && *g_p == cfg.game_exe
        && *c_p == cfg.cache_root
        && *d_p == cfg.data_root
    {
        return (g_l.clone(), c_l.clone(), d_l.clone());
    }
    let game_lbl = if cfg.game_exe.trim().is_empty() {
        hw.game_drive_label.clone()
    } else {
        detect_storage_type(&cfg.game_exe).1
    };
    let cache_lbl = if cfg.cache_root.trim().is_empty() {
        "Not Set".to_owned()
    } else {
        detect_storage_type(&cfg.cache_root).1
    };
    let data_lbl = if cfg.data_root.trim().is_empty() {
        "Not Set".to_owned()
    } else {
        detect_storage_type(&cfg.data_root).1
    };
    *guard = Some((
        cfg.game_exe.clone(),
        cfg.cache_root.clone(),
        cfg.data_root.clone(),
        game_lbl.clone(),
        cache_lbl.clone(),
        data_lbl.clone(),
    ));
    (game_lbl, cache_lbl, data_lbl)
}

/// Renders the two-column console-style Storage & Threading subtab.
fn draw_streaming_subtab(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    worker: &Arc<Mutex<WorkerState>>,
    focus_key: &mut String,
) {
    let (sl_ok, fsr_ok) = cfg.sdk_presence();
    if !focus_key.starts_with("dstorage")
        && !matches!(
            focus_key.as_str(),
            "staging_mb" | "hdd_prefetch" | "dstorage_workers" | "store_cap" | "hdd_layout" | "stream_budget" | "kept_mips" | "thin_threads" | "pipeline_workers" | "pipeline_smooth" | "opt_record_priority" | "opus_async" | "lasting_live_wait_ms" | "vendor_cache" | "binary_cache" | "preload_launch" | "skip_pipeline_hold" | "zlib_unpack" | "ssd_shaders" | "ssd_pipelines"
        )
    {
        *focus_key = "dstorage_hdd".into();
    }

    let (game_drv, cache_drv, data_drv) = cached_folder_drives(cfg, hw);
    let ram_gb = (hw.total_ram_mb as f64 / 1024.0).round() as u64;
    let vram_gb = hw.vram_mb as f64 / 1024.0;
    let form_tag = if hw.is_laptop() { "Laptop" } else { "Desktop" };
    Frame::new()
        .fill(pal.card_alt.gamma_multiply(0.55))
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(crate::i18n::translate_ui("Storage:")).size(11.5).color(pal.text_muted));
                ui.label(RichText::new(format!("Game {game_drv}")).size(11.5).strong().color(pal.cyan));
                ui.label(RichText::new(crate::i18n::translate_ui("·")).color(pal.text_muted));
                ui.label(RichText::new(format!("Cache {cache_drv}")).size(11.5).strong().color(pal.peach));
                ui.label(RichText::new(crate::i18n::translate_ui("·")).color(pal.text_muted));
                ui.label(RichText::new(format!("Data {data_drv}")).size(11.5).strong().color(pal.text));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(crate::i18n::translate_ui("Profile:")).size(11.5).color(pal.text_muted));
                ui.label(
                    RichText::new(format!(
                        "{} · {} RAM · {:.1} GB VRAM ({form_tag})",
                        hw.cpu_topology.summary_label(),
                        format!("{ram_gb} GB"),
                        vram_gb,
                    ))
                    .size(11.5)
                    .strong()
                    .color(pal.text),
                );
                if hw.cpu_topology.is_hybrid {
                    ui.label(RichText::new(crate::i18n::translate_ui("·")).color(pal.text_muted));
                    ui.label(
                        RichText::new(format!(
                            "Hybrid P/E: title on {}P-threads, workers on all {}T",
                            hw.cpu_topology.p_logical_cpus, hw.logical_cpus
                        ))
                        .size(11.0)
                        .color(pal.cyan),
                    );
                }
            });
            if hw.vram_mb <= 7_000 {
                ui.label(
                    RichText::new(crate::i18n::translate_ui("6 GB VRAM limit: keep Stream Budget <= 1800 MB, Kept Mips <= 128 MB, RT Off, and FG <= 2x to avoid WDDM 5-FPS spills."))
                        .size(11.0)
                        .color(pal.peach),
                );
            }
        });
    ui.add_space(8.0);

    let pane_h = ui.available_height().clamp(540.0, 660.0);
    let avail_w = ui.available_width();
    let left_w = (avail_w * 0.60).clamp(320.0, 480.0);
    let right_w = (avail_w - left_w - 14.0).max(220.0);

    ui.horizontal_top(|ui| {
        let left = ui.allocate_ui_with_layout(
            Vec2::new(left_w, pane_h),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.set_min_width(left_w);
                ui.set_max_width(left_w);
            console_section_label(ui, pal, "Storage & DirectStorage Streaming");

            let (_, f_hdd) = console_toggle_row(
                ui,
                pal,
                focus_key == "dstorage_hdd",
                false,
                "HDD Sequential I/O Reader",
                &mut cfg.dstorage_hdd_io,
            );
            if f_hdd {
                *focus_key = "dstorage_hdd".into();
            }

            let stages = [64u32, 128, 192, 256, 512];
            let stage_labels = ["64 MB", "128 MB", "192 MB", "256 MB", "512 MB"];
            let mut s_idx = stages.iter().position(|s| *s == cfg.dstorage_staging_mb).unwrap_or(2);
            let (s_chg, f_s, _) = console_select_row(
                ui,
                pal,
                focus_key == "staging_mb",
                false,
                "staging_mb",
                "DirectStorage Staging",
                &stage_labels,
                &mut s_idx,
                false,
            );
            if f_s {
                *focus_key = "staging_mb".into();
            }
            if s_chg {
                cfg.dstorage_staging_mb = stages[s_idx];
            }

            let (_, f_pf) = console_toggle_row(
                ui,
                pal,
                focus_key == "hdd_prefetch",
                !cfg.dstorage_hdd_io,
                "HDD Standby RAM Prefetch",
                &mut cfg.hdd_prefetch,
            );
            if f_pf {
                *focus_key = "hdd_prefetch".into();
            }

            let ds_counts = [0u32, 2, 3, 4, 6, 8];
            let ds_labels = ["Auto", "2 threads", "3 threads", "4 threads", "6 threads", "8 threads"];
            let mut ds_idx = ds_counts.iter().position(|w| *w == cfg.dstorage_workers).unwrap_or(0);
            let (ds_chg, f_ds, _) = console_select_row(
                ui,
                pal,
                focus_key == "dstorage_workers",
                false,
                "dstorage_workers",
                "DirectStorage I/O Workers",
                &ds_labels,
                &mut ds_idx,
                false,
            );
            if f_ds {
                *focus_key = "dstorage_workers".into();
            }
            if ds_chg {
                cfg.dstorage_workers = ds_counts[ds_idx];
            }

            let caps = STORE_CAP_STEPS_GB;
            let cap_labels: Vec<String> = caps
                .iter()
                .map(|c| if *c == 0 { "Auto".to_owned() } else { format!("{c} GB") })
                .collect();
            let cap_refs: Vec<&str> = cap_labels.iter().map(String::as_str).collect();
            let mut sc_idx = caps.iter().position(|c| *c == cfg.texture_store_cap_gb).unwrap_or(0);
            let (sc_chg, f_sc, _) = console_select_row(
                ui,
                pal,
                focus_key == "store_cap",
                false,
                "store_cap",
                "Texture Store Cap",
                &cap_refs,
                &mut sc_idx,
                false,
            );
            if f_sc {
                *focus_key = "store_cap".into();
            }
            if sc_chg {
                cfg.texture_store_cap_gb = caps[sc_idx];
            }
            let (_, cache_free) = cached_drive_scan(&cfg.cache_root);
            if let Some(free) = cache_free {
                let cap_over_room = cfg.texture_store_cap_gb > 0
                    && f64::from(cfg.texture_store_cap_gb) > free - CACHE_FREE_FLOOR_GB;
                let (txt, col) = match cache_free_status(free) {
                    CacheFree::Paused => (
                        format!("Cache drive: {free:.1} GB free, under the {CACHE_FREE_FLOOR_GB:.0} GB floor. The texture store stops writing until space is freed."),
                        pal.pink,
                    ),
                    CacheFree::Low => (
                        format!("Cache drive: {free:.1} GB free, close to the {CACHE_FREE_FLOOR_GB:.0} GB floor where the texture store stops writing."),
                        pal.peach,
                    ),
                    CacheFree::Ok if cap_over_room => (
                        format!("Cache drive: {free:.1} GB free. The cap is above the space over the {CACHE_FREE_FLOOR_GB:.0} GB floor, so the floor stops the store first."),
                        pal.peach,
                    ),
                    CacheFree::Ok => (format!("Cache drive: {free:.1} GB free."), pal.text_muted),
                };
                ui.label(RichText::new(txt).size(11.5).color(col));
            }

            console_section_label(ui, pal, "HDD Optimized Layout");
            let (_, f_hl) = console_toggle_row(
                ui,
                pal,
                focus_key == "hdd_layout",
                false,
                "Use HDD Layout",
                &mut cfg.hdd_layout_enabled,
            );
            if f_hl {
                *focus_key = "hdd_layout".into();
            }
            let layout_cache = launcher_cache_dir(cfg, hw);
            let (lst, times) = cached_layout_status(&layout_cache);
            let (ltxt, lcol) = layout_status_line(&lst, pal);
            ui.label(RichText::new(ltxt).size(11.5).color(lcol));
            let busy = worker.lock().unwrap_or_else(|e| e.into_inner()).busy;
            let mut layout_action: Option<&'static str> = None;
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!busy, soft_btn("Check Space", pal)).clicked() {
                    layout_action = Some("plan");
                }
                let build_lbl = if lst.state == "partial" || (lst.state == "failed" && lst.built_mb > 0) {
                    "Resume Build"
                } else if matches!(lst.state.as_str(), "built" | "checked") {
                    "Rebuild"
                } else {
                    "Build"
                };
                if ui.add_enabled(!busy && lst.state != "none", soft_btn(build_lbl, pal)).clicked() {
                    layout_action = Some("build");
                }
                let built = matches!(lst.state.as_str(), "built" | "checked" | "outdated");
                if ui.add_enabled(!busy && built, soft_btn("Hash Check", pal)).clicked() {
                    layout_action = Some("verify");
                }
                if ui.add_enabled(!busy && lst.exists, soft_btn("Undo", pal)).clicked() {
                    layout_action = Some("undo");
                }
            });
            if let Some(action) = layout_action {
                *LAYOUT_STATUS_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
                spawn_hdd_layout(cfg.clone(), hw.clone(), action, Arc::clone(worker));
            }
            let load_txt = load_time_summary(&times).unwrap_or_else(|| {
                "Load times show here after a run reaches the world. Turn the HDD Sequential I/O Reader off for a run to compare.".into()
            });
            ui.label(RichText::new(load_txt).size(11.0).color(pal.text_muted));

            draw_zlib_unpack_section(ui, pal, cfg, hw, worker, focus_key);

            console_section_label(ui, pal, "Memory");
            let stream_budgets = [0u32, 1600, 1800, 2000, 2400, 3000, 4000, 5000, 6000];
            let sb_labels = ["Auto", "1600 MB", "1800 MB", "2000 MB", "2400 MB", "3000 MB", "4000 MB", "5000 MB", "6000 MB"];
            let mut sb_idx = stream_budgets.iter().position(|b| *b == cfg.stream_budget_mb).unwrap_or(0);
            let (sb_chg, f_sb, _) = console_select_row(
                ui,
                pal,
                focus_key == "stream_budget",
                false,
                "stream_budget",
                "Stream Budget",
                &sb_labels,
                &mut sb_idx,
                false,
            );
            if f_sb {
                *focus_key = "stream_budget".into();
            }
            if sb_chg {
                cfg.stream_budget_mb = stream_budgets[sb_idx];
            }
            if hw.vram_mb <= 7_000 && cfg.stream_budget_mb > 2000 {
                ui.label(
                    RichText::new(crate::i18n::translate_ui("Above 1800 MB on 6 GB VRAM risks WDDM shared-memory spilling (5-FPS cliff)."))
                        .size(11.0)
                        .color(pal.pink),
                );
            }

            let kept_caps = [0u32, 128, 192, 256, 384, 512, 768];
            let km_labels = ["Auto", "128 MB", "192 MB", "256 MB", "384 MB", "512 MB", "768 MB"];
            let mut km_idx = kept_caps.iter().position(|k| *k == cfg.kept_mips_mb).unwrap_or(0);
            let (km_chg, f_km, _) = console_select_row(
                ui,
                pal,
                focus_key == "kept_mips",
                false,
                "kept_mips",
                "Kept Mip Cap",
                &km_labels,
                &mut km_idx,
                false,
            );
            if f_km {
                *focus_key = "kept_mips".into();
            }
            if km_chg {
                cfg.kept_mips_mb = kept_caps[km_idx];
            }

            let commit_txt = if hw.commit_limit_mb == 0 {
                "Commit limit: unknown".to_owned()
            } else {
                format!(
                    "Commit limit {:.1} GB (RAM {:.1} GB + page file {:.1} GB)",
                    hw.commit_limit_mb as f64 / 1024.0,
                    hw.total_ram_mb as f64 / 1024.0,
                    hw.page_file_mb() as f64 / 1024.0
                )
            };
            let pagefile_small = hw.page_file_small(cfg.effective_console_series_x());
            ui.label(
                RichText::new(commit_txt)
                    .size(11.5)
                    .color(if pagefile_small { pal.pink } else { pal.text_muted }),
            );
            if pagefile_small {
                ui.label(
                    RichText::new(crate::i18n::translate_ui("Commit/page file tight: set Windows page file to System managed or >=16 GB on an SSD."))
                        .size(11.5)
                        .color(pal.pink),
                );
            }

            console_section_label(ui, pal, "Shader Caches & Workers");
            let rec_counts = [0u32, 5, 6, 7, 8];
            let rec_labels = ["Auto", "5 threads (Title)", "6 threads", "7 threads", "8 threads"];
            let mut rec_idx = rec_counts.iter().position(|w| *w == cfg.thin_threads).unwrap_or(0);
            let (rec_chg, f_rec, _) = console_select_row(
                ui,
                pal,
                focus_key == "thin_threads",
                false,
                "thin_threads",
                "Recording Workers",
                &rec_labels,
                &mut rec_idx,
                false,
            );
            if f_rec {
                *focus_key = "thin_threads".into();
            }
            if rec_chg {
                cfg.thin_threads = rec_counts[rec_idx];
            }

            let w_counts = [2u32, 3, 4, 6, 8];
            let w_labels = ["2 threads", "3 threads", "4 threads", "6 threads", "8 threads"];
            let mut w_idx = w_counts.iter().position(|w| *w == cfg.pipeline_workers).unwrap_or(1);
            let (w_chg, f_w, _) = console_select_row(
                ui,
                pal,
                focus_key == "pipeline_workers",
                false,
                "pipeline_workers",
                "PSO Background Workers",
                &w_labels,
                &mut w_idx,
                false,
            );
            if f_w {
                *focus_key = "pipeline_workers".into();
            }
            if w_chg {
                cfg.pipeline_workers = w_counts[w_idx];
            }

            let smooth_opts = [("auto", "Auto"), ("on", "On (8 ms)"), ("off", "Off")];
            let smooth_labels = ["Auto", "On (8 ms)", "Off"];
            let mut sm_idx = smooth_opts.iter().position(|(k, _)| *k == cfg.pipeline_smooth.as_str()).unwrap_or(0);
            let (sm_chg, f_sm, _) = console_segmented_row(
                ui,
                pal,
                focus_key == "pipeline_smooth",
                false,
                "Smooth PSO Compiles",
                &smooth_labels,
                &mut sm_idx,
                false,
            );
            if f_sm {
                *focus_key = "pipeline_smooth".into();
            }
            if sm_chg {
                cfg.pipeline_smooth = smooth_opts[sm_idx].0.to_owned();
            }

            // --- Pipeline RAM policy (customizable; Auto evicts on <=16 GB RAM) ---
            let keep_labels = ["Auto", "Evict Unused", "Keep All"];
            let mut kp_idx = match cfg.keep_drawn_pipelines {
                crate::config::TriState::Auto => 0,
                crate::config::TriState::Off => 1,
                crate::config::TriState::On => 2,
            };
            let (kp_chg, f_kp, _) = console_segmented_row(
                ui, pal, focus_key == "keep_pipelines", false, "Keep Drawn Pipelines", &keep_labels, &mut kp_idx, false,
            );
            if f_kp {
                *focus_key = "keep_pipelines".into();
            }
            if kp_chg {
                cfg.keep_drawn_pipelines = [
                    crate::config::TriState::Auto,
                    crate::config::TriState::Off,
                    crate::config::TriState::On,
                ][kp_idx];
            }
            let floors = [0u32, 512, 1024, 1536, 2048];
            let floor_labels = ["Auto", "512 MB", "1024 MB", "1536 MB", "2048 MB"];
            let mut fl_idx = floors.iter().position(|v| *v == cfg.pipeline_ram_floor_mb).unwrap_or(0);
            let (fl_chg, f_fl, _) = console_select_row(
                ui, pal, focus_key == "pipeline_ram_floor", false, "pipeline_ram_floor", "Pipeline RAM Floor",
                &floor_labels, &mut fl_idx, false,
            );
            if f_fl {
                *focus_key = "pipeline_ram_floor".into();
            }
            if fl_chg {
                cfg.pipeline_ram_floor_mb = floors[fl_idx];
            }

            let routes = [VendorCacheMode::AutoDetect, VendorCacheMode::Nvidia, VendorCacheMode::Amd];
            let route_labels = ["Auto", "NVIDIA", "AMD"];
            let mut r_idx = routes.iter().position(|r| *r == cfg.vendor_cache_mode).unwrap_or(0);
            let (r_chg, f_r, _) = console_segmented_row(
                ui,
                pal,
                focus_key == "vendor_cache",
                false,
                "Active GPU Cache Route",
                &route_labels,
                &mut r_idx,
                false,
            );
            if f_r {
                *focus_key = "vendor_cache".into();
            }
            if r_chg {
                cfg.vendor_cache_mode = routes[r_idx];
            }

            let (_, f_bc) = console_toggle_row(
                ui,
                pal,
                focus_key == "binary_cache",
                false,
                "Pipeline Binary Library",
                &mut cfg.pipeline_binary_cache,
            );
            if f_bc {
                *focus_key = "binary_cache".into();
            }

            let (_, f_ps) = console_toggle_row(
                ui,
                pal,
                focus_key == "ssd_pipelines",
                false,
                "Pipelines On SSD",
                &mut cfg.pipelines_on_ssd,
            );
            if f_ps {
                *focus_key = "ssd_pipelines".into();
            }

            let (_, f_pl) = console_toggle_row(
                ui,
                pal,
                focus_key == "preload_launch",
                false,
                "Verify Shaders Before Launch",
                &mut cfg.preload_before_launch,
            );
            if f_pl {
                *focus_key = "preload_launch".into();
            }

            let (_, f_sh) = console_toggle_row(
                ui,
                pal,
                focus_key == "skip_pipeline_hold",
                false,
                "Skip Startup Pipeline Hold",
                &mut cfg.skip_startup_pipeline_hold,
            );
            if f_sh {
                *focus_key = "skip_pipeline_hold".into();
            }

            let (_, f_prio) = console_toggle_row(
                ui,
                pal,
                focus_key == "opt_record_priority",
                false,
                "Audio / Asset Stream Priority",
                &mut cfg.opt_record_priority,
            );
            if f_prio {
                *focus_key = "opt_record_priority".into();
            }

            let (_, f_opus) = console_toggle_row(
                ui,
                pal,
                focus_key == "opus_async",
                false,
                "Async Opus Audio Decode",
                &mut cfg.opus_async,
            );
            if f_opus {
                *focus_key = "opus_async".into();
            }

            let waits = [25u32, 50, 100, 250, 4000];
            let lw_labels = ["25 ms", "50 ms", "100 ms", "250 ms", "4000 ms (Full)"];
            let mut lw_idx = waits.iter().position(|w| *w == cfg.lasting_live_wait_ms).unwrap_or(1);
            let (lw_chg, f_lw, _) = console_select_row(
                ui,
                pal,
                focus_key == "lasting_live_wait_ms",
                false,
                "lasting_live_wait_ms",
                "Live Pipeline Wait Cap",
                &lw_labels,
                &mut lw_idx,
                false,
            );
            if f_lw {
                *focus_key = "lasting_live_wait_ms".into();
            }
            if lw_chg {
                cfg.lasting_live_wait_ms = waits[lw_idx];
            }
        },
        );

        ui.add_space(14.0);
        ui.allocate_ui_with_layout(
            Vec2::new(right_w, pane_h),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.set_min_width(right_w);
                ui.set_max_width(right_w);
                let doc = describe_setting(focus_key, cfg, hw, sl_ok, fsr_ok);
                crate::theme::sticky_detail_pane(ui, pal, &doc, cfg, hw, left.response.rect.height(), "perf_streaming_detail");
            },
        );
    });
}

// --- Zlib Unpack ---

struct UnpackPopup {
    open: bool,
    selected: std::collections::HashSet<String>,
    copy_shaders: bool,
    list: Vec<UnpackArchive>,
    /// The chosen folder's drive line and whether it is an HDD.
    drive: Option<(String, bool)>,
    scanned: Option<std::time::Instant>,
}

static UNPACK_POPUP: Mutex<Option<UnpackPopup>> = Mutex::new(None);
static UNPACK_SUMMARY_CACHE: Mutex<Option<(String, std::time::Instant, String)>> = Mutex::new(None);

fn cached_unpack_summary(cfg: &LauncherConfig, cache: &Path) -> String {
    let mut guard = UNPACK_SUMMARY_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let key = format!("{}|{}", cfg.zlib_unpack_dir, cache.display());
    if let Some((k, at, s)) = guard.as_ref()
        && *k == key
        && at.elapsed() < Duration::from_secs(2)
    {
        return s.clone();
    }
    let s = unpack_summary(cfg, cache);
    *guard = Some((key, std::time::Instant::now(), s.clone()));
    s
}

fn unpack_drive_line(dir: &str) -> Option<(String, bool)> {
    if dir.is_empty() {
        return None;
    }
    let (is_hdd, kind) = detect_storage_type(dir);
    let free = drive_space_gb(dir).map(|(f, _)| format!(", {f:.1} GB free")).unwrap_or_default();
    Some(if is_hdd {
        (
            format!("Drive: {kind}{free}. Unpacked data is larger than the archive data, so on an HDD it can load slower than the archive. A folder on an SSD is recommended."),
            true,
        )
    } else {
        (format!("Drive: {kind}{free}."), false)
    })
}

/// The Zlib Unpack rows of Streaming & Threads, and the popup they open.
fn draw_zlib_unpack_section(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    worker: &Arc<Mutex<WorkerState>>,
    focus_key: &mut String,
) {
    console_section_label(ui, pal, "Zlib Unpack & SSD Shaders");
    let (_, f_zu) = console_toggle_row(
        ui,
        pal,
        focus_key == "zlib_unpack",
        false,
        "Use Unpacked Archives",
        &mut cfg.zlib_unpack_enabled,
    );
    if f_zu {
        *focus_key = "zlib_unpack".into();
    }
    let (_, f_ss) = console_toggle_row(
        ui,
        pal,
        focus_key == "ssd_shaders",
        false,
        "Shaders From SSD Copy",
        &mut cfg.ssd_shaders_enabled,
    );
    if f_ss {
        *focus_key = "ssd_shaders".into();
    }
    let cache = launcher_cache_dir(cfg, hw);
    ui.label(RichText::new(cached_unpack_summary(cfg, &cache)).size(11.5).color(pal.text_muted));
    let busy = worker.lock().unwrap_or_else(|e| e.into_inner()).busy;
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(!busy, soft_btn("Choose Archives...", pal)).clicked() {
            let mut guard = UNPACK_POPUP.lock().unwrap_or_else(|e| e.into_inner());
            let st = guard.get_or_insert_with(|| UnpackPopup {
                open: false,
                selected: Default::default(),
                copy_shaders: true,
                list: Vec::new(),
                drive: None,
                scanned: None,
            });
            st.open = true;
            st.scanned = None;
            *focus_key = "zlib_unpack".into();
        }
        let dir = cfg.zlib_unpack_dir.trim();
        if ui.add_enabled(!dir.is_empty(), soft_btn("Open Folder", pal)).clicked() {
            open_folder(Path::new(dir));
        }
    });
    let ctx = ui.ctx().clone();
    draw_unpack_popup(&ctx, pal, cfg, hw, worker);
}

/// The archive checklist, folder picker and unpack / delete actions.
fn draw_unpack_popup(
    ctx: &egui::Context,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    worker: &Arc<Mutex<WorkerState>>,
) {
    let mut guard = UNPACK_POPUP.lock().unwrap_or_else(|e| e.into_inner());
    let Some(state) = guard.as_mut() else {
        return;
    };
    if !state.open {
        return;
    }
    let cache = launcher_cache_dir(cfg, hw);
    let (busy, unpacking, progress, status) = {
        let st = worker.lock().unwrap_or_else(|e| e.into_inner());
        (st.busy, st.active_task == ActiveTask::UnpackingArchives, st.progress, st.status.clone())
    };
    let every = Duration::from_secs(if unpacking { 2 } else { 5 });
    if state.scanned.is_none_or(|t| t.elapsed() > every) {
        state.list = scan_unpack_archives(cfg, &cache);
        state.drive = unpack_drive_line(cfg.zlib_unpack_dir.trim());
        state.scanned = Some(std::time::Instant::now());
    }
    let mut request: Option<(&'static str, Vec<String>, Option<String>, bool)> = None;
    let mut close = false;
    egui::Window::new("zlib_unpack_modal")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(600.0, 560.0))
        .frame(
            Frame::new()
                .fill(pal.card)
                .stroke(Stroke::new(1.5_f32, pal.cyan))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(18)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(crate::i18n::translate_ui("Zlib Unpack")).size(17.5).strong().color(pal.cyan));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(soft_btn("Close", pal)).clicked() {
                        close = true;
                    }
                });
            });
            ui.label(
                RichText::new(
                    "Pick the archives to unpack. The zlib requests the game made from them (recorded every run) are inflated into the folder below, and later runs read them from there with no archive read and no inflate. The game files are not changed.",
                )
                .size(11.5)
                .color(pal.text_muted),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(crate::i18n::translate_ui("Folder:")).size(12.0).color(pal.text_muted));
                let dir = cfg.zlib_unpack_dir.trim();
                ui.label(
                    RichText::new(if dir.is_empty() { "Not chosen" } else { dir })
                        .size(12.0)
                        .strong()
                        .color(pal.peach),
                );
                if ui.add_enabled(!busy, soft_btn("Choose Folder...", pal)).clicked()
                    && let Some(d) = rfd::FileDialog::new()
                        .set_title("Select a Folder for Unpacked Archives")
                        .pick_folder()
                {
                    cfg.zlib_unpack_dir = d.display().to_string();
                    state.scanned = None;
                }
            });
            if let Some((line, is_hdd)) = &state.drive {
                ui.label(RichText::new(line).size(11.0).color(if *is_hdd { pal.pink } else { pal.text_muted }));
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add(soft_btn("Select Recorded", pal)).clicked() {
                    state.selected = state.list.iter().filter(|a| a.recorded > 0).map(|a| a.key.clone()).collect();
                }
                if ui.add(soft_btn("Select None", pal)).clicked() {
                    state.selected.clear();
                }
            });
            egui::ScrollArea::vertical()
                .max_height(250.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if state.list.is_empty() {
                        ui.label(
                            RichText::new(crate::i18n::translate_ui("No .rpf archives found next to the game executable."))
                                .size(12.0)
                                .color(pal.text_muted),
                        );
                    }
                    for a in &state.list {
                        let mut on = state.selected.contains(&a.key);
                        let rec = if a.recorded == 0 {
                            "no zlib reads recorded".to_owned()
                        } else {
                            format!("{} requests, {} MB unpacked", a.recorded, a.recorded_mb)
                        };
                        let text = format!("{}  ·  {} MB  ·  {rec}", a.name, a.size_mb);
                        if ui.checkbox(&mut on, RichText::new(text).size(12.0).color(pal.text)).changed() {
                            if on {
                                state.selected.insert(a.key.clone());
                            } else {
                                state.selected.remove(&a.key);
                            }
                        }
                        if !a.state.is_empty() {
                            let (t, c) = if a.state == "built" {
                                (format!("        unpacked: {} MB", a.unpacked_mb), pal.cyan)
                            } else {
                                (format!("        unpacked copy outdated ({} MB): unpack it again", a.unpacked_mb), pal.peach)
                            };
                            ui.label(RichText::new(t).size(11.0).color(c));
                        }
                    }
                });
            ui.add_space(4.0);
            let paths: Vec<String> =
                state.list.iter().filter(|a| state.selected.contains(&a.key)).map(|a| a.path.clone()).collect();
            let need: u64 = state
                .list
                .iter()
                .filter(|a| state.selected.contains(&a.key))
                .map(|a| a.recorded_mb)
                .sum();
            ui.label(
                RichText::new(format!("{} selected, about {need} MB to write.", paths.len()))
                    .size(11.5)
                    .color(pal.text_muted),
            );
            ui.checkbox(
                &mut state.copy_shaders,
                RichText::new(crate::i18n::translate_ui("Also copy shaders.rpf to the cache folder (SSD) for shader streaming"))
                    .size(12.0)
                    .color(pal.text),
            );
            let dir_set = !cfg.zlib_unpack_dir.trim().is_empty();
            let out = dir_set.then(|| cfg.zlib_unpack_dir.trim().to_owned());
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let can_unpack = !busy && ((dir_set && !paths.is_empty()) || state.copy_shaders);
                if ui.add_enabled(can_unpack, primary_btn("Unpack Selected", pal)).clicked() {
                    let archives = if dir_set { paths.clone() } else { Vec::new() };
                    request = Some(("build", archives, out.clone(), state.copy_shaders));
                }
                if ui.add_enabled(!busy && dir_set && !paths.is_empty(), soft_btn("Delete Selected", pal)).clicked() {
                    request = Some(("delete", paths.clone(), out.clone(), false));
                }
                if ui.add_enabled(!busy && dir_set, soft_btn("Delete All Unpacked", pal)).clicked() {
                    request = Some(("delete", Vec::new(), out.clone(), false));
                }
                if ui.add_enabled(!busy, soft_btn("Remove Shader Copy", pal)).clicked() {
                    request = Some(("delete", Vec::new(), None, true));
                }
            });
            if unpacking {
                ui.add(egui::ProgressBar::new(progress).text(status.clone()));
            } else if status.starts_with("zlib unpack") {
                ui.label(RichText::new(&status).size(11.5).color(pal.text));
            }
        });
    if close {
        state.open = false;
    }
    if let Some((action, archives, out, shaders)) = request {
        if action == "build" && out.is_some() && !archives.is_empty() {
            cfg.zlib_unpack_enabled = true;
        }
        if action == "build" && shaders {
            cfg.ssd_shaders_enabled = true;
        }
        state.scanned = None;
        *UNPACK_SUMMARY_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        spawn_zlib_unpack(cfg.clone(), hw.clone(), action, archives, out, shaders, Arc::clone(worker));
    }
}

/// Renders the complete Core & Optional SDK catalog, SHA-256 status, and update notifier.
fn draw_sdk_subtab(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    worker: &Arc<Mutex<WorkerState>>,
    sdk_updates: &Arc<Mutex<SdkUpdateState>>,
    live_watch: bool,
    toast_out: &mut Option<String>,
) {
    let busy = worker.lock().unwrap_or_else(|e| e.into_inner()).busy;
    let inspections = inspect_all_cached(&cfg.runtime_dir, Some(ui.ctx()));
    let upd_snapshot = sdk_updates.lock().unwrap_or_else(|e| e.into_inner()).clone();

    if !upd_snapshot.checked_once && !upd_snapshot.checking {
        spawn_sdk_update_check(cfg.runtime_dir.clone(), Arc::clone(sdk_updates));
    }

    // Header actions + SDK Update Notifier bar.
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(!busy, primary_btn("Install All Core SDKs", pal))
            .on_hover_text(crate::i18n::translate_ui("Downloads and SHA-256 verifies NVIDIA DLSS, Streamline, and Universal MFG-Unlocker."))
            .clicked()
        {
            spawn_install_core_sdks(cfg.runtime_dir.clone(), Arc::clone(worker), Some(Arc::clone(sdk_updates)));
        }
        if ui
            .add_enabled(!upd_snapshot.checking, soft_btn(if upd_snapshot.checking { "Checking SDKs..." } else { "Check SDK Updates" }, pal))
            .clicked()
        {
            spawn_sdk_online_check(cfg.runtime_dir.clone(), Arc::clone(sdk_updates));
        }
        ui.checkbox(&mut cfg.sdk_auto_update, tr(&cfg.launcher_language, "sdk.auto_update_all")).on_hover_text(
            crate::i18n::translate_ui("Installs the launcher's newest hash-verified build of each ticked SDK, never while the game runs. GitHub is asked at most once a day."),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(soft_btn("Open Cache Root", pal)).clicked() {
                open_folder(Path::new(&cfg.cache_root));
            }
            if ui.add(soft_btn("Open Active Cache", pal)).clicked() {
                open_folder(&cfg.effective_cache_dir(hw));
            }
        });
    });

    let installed_count = SDK_CATALOG
        .iter()
        .filter(|sp| inspections.get(sp.id).is_some_and(|i| i.integrity != SdkIntegrity::NotInstalled))
        .count();
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
        let dot_c = if live_watch { Color32::from_rgb(55, 214, 122) } else { pal.text_muted };
        ui.painter().circle_filled(dot_r.center(), 3.6, dot_c);
        let watch_txt = if live_watch {
            crate::i18n::translate_ui("Live file tracking active")
        } else {
            crate::i18n::translate_ui("Untracked")
        };
        ui.label(RichText::new(watch_txt).size(11.0).color(if live_watch { pal.cyan } else { pal.text_muted }));
        ui.label(RichText::new("·").size(11.0).color(pal.text_muted));
        ui.label(RichText::new(format!("{installed_count}/{} installed", SDK_CATALOG.len())).size(11.0).color(pal.text_muted));
        if let Some(at) = upd_snapshot.last_checked_at {
            ui.label(RichText::new("·").size(11.0).color(pal.text_muted));
            ui.label(
                RichText::new(format!("Last checked: {}", crate::file_track::human_age(at)))
                    .size(11.0)
                    .color(pal.text_muted),
            );
        }
    });

    static SELECTED_SDKS: std::sync::OnceLock<Mutex<std::collections::BTreeSet<String>>> = std::sync::OnceLock::new();
    let sel_lock = SELECTED_SDKS.get_or_init(|| Mutex::new(std::collections::BTreeSet::new()));
    let selected_count = sel_lock.lock().unwrap_or_else(|e| e.into_inner()).len();
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        if ui.add(soft_btn("Select All", pal)).clicked() {
            let mut s = sel_lock.lock().unwrap_or_else(|e| e.into_inner());
            s.extend(SDK_CATALOG.iter().map(|sp| sp.id.to_owned()));
        }
        if ui.add(soft_btn("Select Installed", pal)).clicked() {
            let mut s = sel_lock.lock().unwrap_or_else(|e| e.into_inner());
            s.clear();
            s.extend(SDK_CATALOG.iter().filter(|sp| inspections.get(sp.id).is_some_and(|i| i.status != SdkStatus::NotInstalled)).map(|sp| sp.id.to_owned()));
        }
    });
    if selected_count > 0 {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{selected_count} selected:")).size(12.0).color(pal.cyan));
            if ui.add_enabled(!busy, primary_btn("Install Selected", pal)).clicked() {
                let picked: Vec<(&'static str, Option<crate::sdks::ResolvedDownload>)> = {
                    let s = sel_lock.lock().unwrap_or_else(|e| e.into_inner());
                    SDK_CATALOG
                        .iter()
                        .filter(|sp| s.contains(sp.id))
                        .map(|sp| {
                            let res = upd_snapshot.notices.iter().find(|n| n.id == sp.id).and_then(|n| n.resolved.clone());
                            (sp.id, res)
                        })
                        .collect()
                };
                crate::sdks::spawn_install_sdks(picked, cfg.runtime_dir.clone(), Arc::clone(worker), Some(Arc::clone(sdk_updates)));
            }
            if ui.add_enabled(!busy, soft_btn("Delete Selected", pal)).clicked() {
                let picked: Vec<String> = sel_lock.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect();
                let mut removed = 0usize;
                for id in &picked {
                    if remove_sdk(id, &cfg.runtime_dir).is_ok() {
                        removed += 1;
                    }
                }
                sdk_updates.lock().unwrap_or_else(|e| e.into_inner()).notices.retain(|n| !picked.contains(&n.id));
                sel_lock.lock().unwrap_or_else(|e| e.into_inner()).clear();
                invalidate_inspection_cache();
                *toast_out = Some(format!("Removed {removed} SDK(s)"));
            }
            if ui.add(soft_btn("Clear", pal)).clicked() {
                sel_lock.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
        });
    }

    if let Some(ref err) = upd_snapshot.error {
        ui.add_space(6.0);
        ui.label(RichText::new(err).size(11.5).color(pal.peach));
    }

    if !upd_snapshot.notices.is_empty() {
        ui.add_space(8.0);
        Frame::new()
            .fill(pal.peach.gamma_multiply(0.12))
            .stroke(Stroke::new(1.0_f32, pal.peach.gamma_multiply(0.55)))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "SDK Update Notifier · {} update{} detected",
                            upd_snapshot.notices.len(),
                            if upd_snapshot.notices.len() == 1 { "" } else { "s" }
                        ))
                        .size(12.0)
                        .strong()
                        .color(pal.peach),
                    );
                    for n in &upd_snapshot.notices {
                        ui.label(
                            RichText::new(format!("· {} ({} -> {})", n.name, n.installed_ver, n.latest_ver))
                                .size(11.0)
                                .color(pal.text_muted),
                        );
                    }
                    let updatable: Vec<(&'static str, Option<crate::sdks::ResolvedDownload>)> = upd_snapshot
                        .notices
                        .iter()
                        .filter(|n| n.can_auto_update)
                        .filter_map(|n| crate::sdks::find_spec(&n.id).map(|sp| (sp.id, n.resolved.clone())))
                        .collect();
                    if !updatable.is_empty() && ui.add_enabled(!busy, primary_btn("Update All", pal)).clicked() {
                        crate::sdks::spawn_install_sdks(updatable, cfg.runtime_dir.clone(), Arc::clone(worker), Some(Arc::clone(sdk_updates)));
                    }
                });
            });
    }

    let mut draw_sdk_row = |ui: &mut Ui, spec: &'static crate::sdks::SdkSpec, insp: &SdkInspection, has_remote_upd: Option<&crate::sdks::SdkUpdateNotice>| {
        let dot_color = match (insp.integrity, insp.status, has_remote_upd.is_some()) {
            (SdkIntegrity::VerifiedPinned | SdkIntegrity::VerifiedManifest, _, false) => Color32::from_rgb(55, 214, 122),
            (SdkIntegrity::ModifiedOnDisk, SdkStatus::Verified, false) => pal.cyan,
            (SdkIntegrity::Partial, _, _) => Color32::from_rgb(232, 178, 56),
            (_, SdkStatus::UpdateAvailable, _) | (_, _, true) => pal.peach,
            _ => pal.text_muted.gamma_multiply(0.6),
        };
        let status_label = match (insp.integrity, insp.status, has_remote_upd) {
            (SdkIntegrity::VerifiedPinned | SdkIntegrity::VerifiedManifest, _, None) => {
                ("Verified".to_owned(), Color32::from_rgb(55, 214, 122))
            }
            (SdkIntegrity::ModifiedOnDisk, SdkStatus::Verified, None) => {
                (crate::i18n::translate_ui("Custom build"), pal.cyan)
            }
            (SdkIntegrity::Partial, _, _) => (
                format!("Partial ({}/{})", insp.present_files, insp.total_files),
                Color32::from_rgb(232, 178, 56),
            ),
            (_, SdkStatus::UpdateAvailable, _) => ("Update available".to_owned(), pal.peach),
            (_, SdkStatus::Verified, Some(_)) => ("Newer release".to_owned(), pal.peach),
            _ => ("Not installed".to_owned(), pal.text_muted),
        };

        Frame::new()
            .fill(pal.card_alt.gamma_multiply(0.60))
            .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let mut is_sel = sel_lock.lock().unwrap_or_else(|e| e.into_inner()).contains(spec.id);
                    if ui.checkbox(&mut is_sel, "").on_hover_text(crate::i18n::translate_ui("Select for batch install or delete")).changed() {
                        let mut s = sel_lock.lock().unwrap_or_else(|e| e.into_inner());
                        if is_sel {
                            s.insert(spec.id.to_owned());
                        } else {
                            s.remove(spec.id);
                        }
                    }
                    // Left title + description + missing file line.
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 250.0).max(200.0));
                        ui.horizontal_wrapped(|ui| {
                            let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                            if insp.status == SdkStatus::Verified && has_remote_upd.is_none() {
                                ui.painter().circle_filled(dot_rect.center(), 4.2, dot_color);
                            } else {
                                ui.painter().circle_stroke(dot_rect.center(), 4.0, Stroke::new(1.3_f32, dot_color));
                            }
                            let display_ver = insp.installed_version.as_deref().unwrap_or(spec.version);
                            let title = if spec.tag_suffix.is_empty() {
                                format!("{} {}", spec.name, display_ver)
                            } else {
                                format!("{} {} {}", spec.name, display_ver, spec.tag_suffix)
                            };
                            ui.label(RichText::new(title).size(13.0).strong().color(pal.text));
                            if let Some(ref pe) = insp.detected_pe_version
                                && pe != display_ver
                            {
                                ui.label(RichText::new(format!("DLL v{pe}")).size(10.5).color(pal.cyan));
                            }
                        });
                        let sub_col = if spec.experimental { pal.text_muted } else { pal.text_muted };
                        ui.label(RichText::new(spec.summary).size(11.0).color(sub_col));
                        if !insp.missing.is_empty() {
                            ui.label(
                                RichText::new(format!("Missing: {}", insp.missing.join(", ")))
                                    .size(10.5)
                                    .color(Color32::from_rgb(232, 178, 56)),
                            );
                        } else if !insp.mismatched.is_empty() {
                            ui.label(
                                RichText::new(format!("Outdated hash: {}", insp.mismatched.join(", ")))
                                    .size(10.5)
                                    .color(pal.peach),
                            );
                        } else if let Some(upd) = has_remote_upd {
                            ui.horizontal_wrapped(|ui| {
                                let cur_ver = insp.installed_version.as_deref().unwrap_or(spec.version);
                                ui.label(
                                    RichText::new(format!("GitHub latest: {} (installed {})", upd.latest_ver, cur_ver))
                                        .size(10.5)
                                        .color(pal.peach),
                                );
                                if !upd.release_url.is_empty() {
                                    ui.hyperlink_to(RichText::new(crate::i18n::translate_ui("Release notes")).size(10.5), &upd.release_url);
                                }
                            });
                        }
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.menu_button("···", |ui| {
                            ui.set_min_width(180.0);
                            if ui.button(crate::i18n::translate_ui("Open SDK Folder")).clicked() {
                                let _ = std::fs::create_dir_all(&insp.folder);
                                open_folder(&insp.folder);
                                ui.close_menu();
                            }
                            if insp.status != SdkStatus::NotInstalled
                                && ui.add_enabled(!busy, egui::Button::new("Re-verify / Reinstall")).clicked()
                            {
                                invalidate_inspection_cache();
                                spawn_install_sdk(spec.id, None, cfg.runtime_dir.clone(), Arc::clone(worker), Some(Arc::clone(sdk_updates)));
                                ui.close_menu();
                            }
                            if insp.status != SdkStatus::NotInstalled
                                && ui.add_enabled(!busy, egui::Button::new("Uninstall SDK")).clicked()
                            {
                                match remove_sdk(spec.id, &cfg.runtime_dir) {
                                    Ok(()) => {
                                        sdk_updates.lock().unwrap_or_else(|e| e.into_inner()).notices.retain(|n| n.id != spec.id);
                                        *toast_out = Some(format!("Removed {}", spec.name));
                                    }
                                    Err(e) => *toast_out = Some(e),
                                }
                                invalidate_inspection_cache();
                                ui.close_menu();
                            }
                        });

                        if insp.status != SdkStatus::Verified || has_remote_upd.is_some() {
                            let is_update = insp.status == SdkStatus::UpdateAvailable || has_remote_upd.is_some();
                            let btn_lbl = if is_update {
                                "⬇ Update"
                            } else {
                                "⬇ Install"
                            };
                            if ui
                                .add_enabled(!busy, primary_btn(btn_lbl, pal))
                                .on_hover_text(format!("Downloads {} from github.com/{} and installs it.", spec.name, spec.repo))
                                .clicked()
                            {
                                let res = has_remote_upd.and_then(|u| u.resolved.clone());
                                spawn_install_sdk(spec.id, res, cfg.runtime_dir.clone(), Arc::clone(worker), Some(Arc::clone(sdk_updates)));
                            }
                        }

                        ui.label(RichText::new(status_label.0).size(11.5).strong().color(status_label.1));
                        if insp.total_files > 0 && insp.present_files > 0 {
                            let meta_txt = if insp.installed_bytes > 0 {
                                format!("{}/{} files · {}", insp.present_files, insp.total_files, crate::download::human_bytes(insp.installed_bytes))
                            } else {
                                format!("{}/{} files", insp.present_files, insp.total_files)
                            };
                            let lbl = ui.label(RichText::new(meta_txt).size(10.5).color(pal.text_muted));
                            if !insp.file_hashes.is_empty() {
                                let tip = insp
                                    .file_hashes
                                    .iter()
                                    .map(|(f, h)| format!("{f}: {}", &h[..8.min(h.len())]))
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                lbl.on_hover_text(tip);
                            }
                        } else if insp.installed_bytes > 0 {
                            let size = crate::download::human_bytes(insp.installed_bytes);
                            ui.label(RichText::new(size).size(10.5).color(pal.text_muted));
                        }
                        if insp.status != SdkStatus::NotInstalled {
                            let mut on = cfg.sdk_auto_update_ids.iter().any(|i| i == spec.id);
                            let tip = "Keep this SDK updated automatically (needs the switch above).";
                            if ui.checkbox(&mut on, tr(&cfg.launcher_language, "sdk.auto_update")).on_hover_text(tip).changed() {
                                cfg.sdk_auto_update_ids.retain(|i| i != spec.id);
                                if on {
                                    cfg.sdk_auto_update_ids.push(spec.id.to_owned());
                                }
                            }
                        }
                    });
                });
            });
    };

    console_section_label(ui, pal, "Core (Recommended)");
    for spec in SDK_CATALOG.iter().filter(|s| s.section == SdkSection::Core) {
        if let Some(insp) = inspections.get(spec.id) {
            let notice = upd_snapshot.notices.iter().find(|n| n.id == spec.id);
            draw_sdk_row(ui, spec, insp, notice);
            ui.add_space(4.0);
        }
    }

    ui.add_space(8.0);
    console_section_label(ui, pal, "Optional");
    for spec in SDK_CATALOG.iter().filter(|s| s.section == SdkSection::Optional) {
        if let Some(insp) = inspections.get(spec.id) {
            let notice = upd_snapshot.notices.iter().find(|n| n.id == spec.id);
            draw_sdk_row(ui, spec, insp, notice);
            ui.add_space(4.0);
        }
    }
}

/// Renders an individual NVIDIA or AMD vendor cache box.
fn vendor_box(
    ui: &mut Ui,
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
                    stats.shader_files, stats.shader_mb, stats.pipeline_files, stats.pipeline_mb, stats.texture_files, stats.texture_mb
                ))
                .size(12.0)
                .color(pal.text_muted),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let pre = primary_btn("Preload Cache", pal).stroke(Stroke::new(1.0_f32, accent));
                if ui
                    .add_enabled(!busy, pre)
                    .on_hover_text(crate::i18n::translate_ui("Translates shaders and preloads D3D12 PSOs (on host GPU, briefly opens the game and auto-closes)."))
                    .clicked()
                {
                    on_preload();
                }
                if ui.add_enabled(!busy, soft_btn("Clear", pal)).clicked() {
                    on_clear();
                }
            });
        });
}

/// Clears vendor shader/pipeline/texture subdirectories cleanly.
fn clear_vendor_cache(dir: &Path, ssd_pipelines: Option<std::path::PathBuf>, worker: &Arc<Mutex<WorkerState>>) {
    for sub in ["shaders", "pipelines", "textures"] {
        let target = dir.join(sub);
        if target.exists() {
            let _ = std::fs::remove_dir_all(&target);
            let _ = std::fs::create_dir_all(&target);
        }
    }
    if let Some(target) = ssd_pipelines.filter(|p| p.exists()) {
        let _ = std::fs::remove_dir_all(&target);
        let _ = std::fs::create_dir_all(&target);
        worker.lock().unwrap_or_else(|e| e.into_inner()).push_log(format!("Cleared pipelines in {}", target.display()));
    }
    let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
    st.stats_dirty = true;
    st.push_log(format!("Cleared cache in {}", dir.display()));
}
