use std::sync::{Arc, Mutex};

use egui::{
    Align, CornerRadius, Frame, Layout, Margin, Pos2, ProgressBar, RichText, ScrollArea, Sense,
    Stroke, Ui, Vec2,
};

use crate::config::LauncherConfig;
use crate::gpu::HardwareInfo;
use crate::i18n::{LANGUAGES, shape_display, tr};
use crate::runner::{
    CacheStats, WorkerState, logs_dir, open_folder, spawn_desktop_shortcut, spawn_export_diagnostics,
};
use crate::theme::{
    Palette, console_segmented_row, console_select_row, helper_text, rounded_card, save_apply_btn,
    section_header, soft_btn,
};
use crate::updater::{UpdateState, UpdateStatus, launch_apply_target, open_url, spawn_update_check, spawn_update_download};

// --- Others & Runtime Log Panel ---
/// Renders launcher language, shortcuts, diagnostics bundle export, and resizable runtime logs.
pub fn draw_others_panel(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    saved_cfg: &LauncherConfig,
    hw: &HardwareInfo,
    nvidia_stats: &CacheStats,
    amd_stats: &CacheStats,
    worker: &Arc<Mutex<WorkerState>>,
    updater: &Arc<Mutex<UpdateState>>,
    diag_expanded: &mut bool,
    on_replay_tour: &mut bool,
    on_save_apply: &mut bool,
    on_revert: &mut bool,
    toast_out: &mut Option<String>,
) {
    let has_other_changes = cfg.launcher_language != saved_cfg.launcher_language
        || cfg.close_on_launch != saved_cfg.close_on_launch
        || cfg.minimize_to_tray != saved_cfg.minimize_to_tray
        || cfg.preload_before_launch != saved_cfg.preload_before_launch;

    rounded_card(ui, pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr(&cfg.launcher_language, "others.header")).size(14.5).strong().color(pal.pink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(save_apply_btn(pal)).clicked() {
                    *on_save_apply = true;
                }
                if has_other_changes
                    && ui
                        .add(soft_btn(&tr(&cfg.launcher_language, "btn.revert"), pal))
                        .on_hover_text(crate::i18n::translate_ui("Discard unsaved Others & Language changes."))
                        .clicked()
                {
                    *on_revert = true;
                }
            });
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new(tr(&cfg.launcher_language, "others.language").to_ascii_uppercase())
                .size(12.0)
                .strong()
                .color(if pal.dark { pal.peach } else { pal.magenta }),
        );
        ui.add_space(4.0);
        let lang_labels: Vec<String> = LANGUAGES.iter().map(|(_, l)| shape_display(l)).collect();
        let lang_refs: Vec<&str> = lang_labels.iter().map(String::as_str).collect();
        let mut l_idx = LANGUAGES
            .iter()
            .position(|(code, _)| code.eq_ignore_ascii_case(&cfg.launcher_language))
            .unwrap_or(0);
        let (l_chg, _, l_rev) = console_select_row(
            ui,
            pal,
            false,
            false,
            "launcher_language",
            &tr(&cfg.launcher_language, "others.language"),
            &lang_refs,
            &mut l_idx,
            cfg.launcher_language != saved_cfg.launcher_language,
        );
        if l_rev {
            cfg.launcher_language = saved_cfg.launcher_language.clone();
        } else if l_chg {
            cfg.launcher_language = LANGUAGES[l_idx].0.to_owned();
        }
        ui.add_space(8.0);
        let win_opts = ["Keep Open", "Minimize on Launch", "Minimize to Tray"];
        let mut win_idx = if cfg.minimize_to_tray {
            2
        } else if cfg.close_on_launch {
            1
        } else {
            0
        };
        let win_dirty = cfg.minimize_to_tray != saved_cfg.minimize_to_tray
            || cfg.close_on_launch != saved_cfg.close_on_launch;
        let (w_chg, _, _) = console_segmented_row(
            ui,
            pal,
            false,
            false,
            "Launcher Window Behavior",
            &win_opts,
            &mut win_idx,
            win_dirty,
        );
        if w_chg {
            match win_idx {
                0 => {
                    cfg.close_on_launch = false;
                    cfg.minimize_to_tray = false;
                }
                1 => {
                    cfg.close_on_launch = true;
                    cfg.minimize_to_tray = false;
                }
                _ => {
                    cfg.close_on_launch = true;
                    cfg.minimize_to_tray = true;
                }
            }
        }
        helper_text(
            ui,
            pal,
            match win_idx {
                0 => "Stays open during gameplay; clicking X exits the launcher.",
                1 => "Minimizes to the taskbar on launch; clicking X exits the launcher.",
                _ => "Smoothly minimizes to the System Tray on launch and on X (right-click tray icon to Exit).",
            },
        );
        ui.add_space(4.0);
        ui.checkbox(&mut cfg.preload_before_launch, crate::i18n::translate_ui("Verify shaders automatically before launch"));

        ui.add_space(8.0);
        let shortcut_res = worker.lock().unwrap_or_else(|e| e.into_inner()).shortcut_result.clone();
        let (upd_status, upd_last_checked) = updater
            .lock()
            .map(|g| (g.status.clone(), g.last_checked))
            .unwrap_or((UpdateStatus::Idle, None));
        let is_checking = matches!(upd_status, UpdateStatus::Checking);
        ui.horizontal_wrapped(|ui| {
            if ui.add(soft_btn("Create Desktop Shortcut", pal)).clicked() {
                *toast_out = Some("Creating Desktop shortcut...".into());
                spawn_desktop_shortcut(cfg.clone(), Arc::clone(worker), ui.ctx().clone());
            }
            if ui.add(soft_btn("Replay Interactive Tour", pal)).clicked() {
                *on_replay_tour = true;
            }
            if ui.add(soft_btn("Export Diagnostics (.zip)", pal)).clicked() {
                *toast_out = Some("Exporting diagnostics bundle...".into());
                spawn_export_diagnostics(
                    cfg.clone(),
                    hw.clone(),
                    nvidia_stats.clone(),
                    amd_stats.clone(),
                    Arc::clone(worker),
                    ui.ctx().clone(),
                );
            }
            if ui.add_enabled(!is_checking, soft_btn("Check for Updates", pal)).clicked() {
                *toast_out = Some("Checking GitHub for updates...".into());
                spawn_update_check(Arc::clone(updater), Some(ui.ctx().clone()), true);
            }
            if ui.add(soft_btn("Open Install Folder", pal)).clicked() {
                let target = if !cfg.runtime_dir.trim().is_empty() && std::path::Path::new(&cfg.runtime_dir).exists() {
                    std::path::PathBuf::from(&cfg.runtime_dir)
                } else {
                    std::env::current_exe()
                        .ok()
                        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
                        .unwrap_or_else(|| std::path::PathBuf::from("."))
                };
                open_folder(&target);
            }
            if ui.add(soft_btn("Export Config (.json)", pal)).clicked()
                && let Some(dest) = rfd::FileDialog::new()
                    .set_title("Export MiamiVice Config")
                    .set_file_name("miamivice_launcher.json")
                    .add_filter("JSON Config", &["json"])
                    .save_file()
            {
                match serde_json::to_string_pretty(cfg) {
                    Ok(json) => {
                        if let Err(err) = std::fs::write(&dest, json) {
                            *toast_out = Some(format!("Failed to export config: {err}"));
                        } else {
                            *toast_out = Some(format!("Exported config to {}", dest.display()));
                        }
                    }
                    Err(err) => *toast_out = Some(format!("Failed to serialize config: {err}")),
                }
            }
            if ui.add(soft_btn("Import Config (.json)", pal)).clicked()
                && let Some(src) = rfd::FileDialog::new()
                    .set_title("Import MiamiVice Config")
                    .add_filter("JSON Config", &["json"])
                    .pick_file()
            {
                match std::fs::read_to_string(&src)
                    .map_err(|e| e.to_string())
                    .and_then(|raw| serde_json::from_str::<LauncherConfig>(&raw).map_err(|e| e.to_string()))
                {
                    Ok(loaded) => {
                        *cfg = loaded;
                        *on_save_apply = true;
                        *toast_out = Some(format!("Imported config from {}", src.display()));
                    }
                    Err(err) => *toast_out = Some(format!("Invalid config file: {err}")),
                }
            }
            if ui.add(soft_btn("Reset to Defaults", pal)).clicked() {
                let saved_paths = (
                    cfg.game_exe.clone(),
                    cfg.runtime_dir.clone(),
                    cfg.cache_root.clone(),
                    cfg.data_root.clone(),
                    cfg.cache_root_custom,
                    cfg.data_root_custom,
                );
                *cfg = LauncherConfig::default();
                if !saved_paths.0.is_empty() {
                    cfg.game_exe = saved_paths.0;
                }
                if !saved_paths.1.is_empty() {
                    cfg.runtime_dir = saved_paths.1;
                }
                if saved_paths.4 && !saved_paths.2.is_empty() {
                    cfg.cache_root = saved_paths.2;
                    cfg.cache_root_custom = true;
                }
                if saved_paths.5 && !saved_paths.3.is_empty() {
                    cfg.data_root = saved_paths.3;
                    cfg.data_root_custom = true;
                }
                *on_save_apply = true;
                *toast_out = Some("Reset launcher settings to defaults (paths preserved).".into());
            }
            if let Some(Ok(_)) = &shortcut_res {
                ui.label(RichText::new(crate::i18n::translate_ui("Shortcut saved on Desktop")).size(12.0).color(pal.cyan));
            } else if let Some(Err(err)) = &shortcut_res {
                ui.label(RichText::new(format!("Shortcut error: {err}")).size(11.5).color(pal.coral));
            }
        });

        match upd_status {
            UpdateStatus::Checking => {
                ui.add_space(6.0);
                ui.label(RichText::new(crate::i18n::translate_ui("Checking GitHub for updates...")).size(12.0).color(pal.text_muted));
            }
            UpdateStatus::UpToDate => {
                ui.add_space(6.0);
                let age = upd_last_checked
                    .map(|t| format!(" (checked {})", crate::file_track::human_age(t)))
                    .unwrap_or_default();
                ui.label(RichText::new(format!("You are on the latest version (v{}){age}.", env!("CARGO_PKG_VERSION"))).size(12.0).color(pal.cyan));
            }
            UpdateStatus::Available(release) => {
                ui.add_space(6.0);
                let age = upd_last_checked
                    .map(|t| format!(" (checked {})", crate::file_track::human_age(t)))
                    .unwrap_or_default();
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("Update v{} available{age}!", release.version)).size(12.0).color(pal.peach));
                    if ui.add(soft_btn("View on GitHub", pal)).clicked() {
                        open_url(&release.html_url);
                    }
                    if ui.add(soft_btn("Download Now", pal)).clicked() {
                        spawn_update_download(Arc::clone(updater), release, cfg.runtime_dir.clone(), Some(ui.ctx().clone()));
                    }
                });
            }
            UpdateStatus::Downloading { progress, status, .. } => {
                ui.add_space(6.0);
                ui.label(RichText::new(status).size(12.0).color(pal.text_muted));
                ui.add(ProgressBar::new(progress).show_percentage());
            }
            UpdateStatus::ReadyToApply { version, apply_target, is_exe_script } => {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("Update v{version} ready.")).size(12.0).color(pal.cyan));
                    if ui.add(soft_btn("Apply & Restart", pal)).clicked() && launch_apply_target(&apply_target, is_exe_script) {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            }
            UpdateStatus::Failed(err) => {
                ui.add_space(6.0);
                ui.label(RichText::new(crate::updater::sanitize_ui_text(&err)).size(11.5).color(pal.coral));
            }
            UpdateStatus::Idle => {
                if let Some(t) = upd_last_checked {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("Last checked: {}", crate::file_track::human_age(t)))
                            .size(11.0)
                            .color(pal.text_muted),
                    );
                }
            }
        }
    });

    ui.add_space(12.0);
    rounded_card(ui, pal, |ui| {
        let hdr = if *diag_expanded { "v  Diagnostics" } else { ">  Diagnostics" };
        if ui.button(RichText::new(hdr).strong().color(pal.pink)).clicked() {
            *diag_expanded = !*diag_expanded;
        }
        helper_text(ui, pal, "Developer crash breadcrumbs and GPU timing counters (keep off for max FPS).");
        if *diag_expanded {
            ui.add_space(4.0);
            ui.checkbox(&mut cfg.use_diag_build, crate::i18n::translate_ui("Use diagnostics build (MiamiViceRuntime-diag.exe / target/diag/MiamiViceRuntime.exe)"));
            ui.checkbox(&mut cfg.dred, crate::i18n::translate_ui("Enable D3D12 DRED breadcrumbs"));
            ui.checkbox(&mut cfg.gpu_timing, crate::i18n::translate_ui("Enable GPU pass timing counters"));
        }
    });

    ui.add_space(12.0);
    rounded_card(ui, pal, |ui| {
        ui.horizontal(|ui| {
            section_header(ui, pal, "Runtime Log");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(soft_btn("Open Logs Folder", pal)).clicked() {
                    let dir = logs_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    open_folder(&dir);
                }
                if ui.add(soft_btn("Clear", pal)).clicked() {
                    worker.lock().unwrap_or_else(|e| e.into_inner()).logs.clear();
                }
                if ui.add(soft_btn("Copy Log", pal)).clicked() {
                    let joined = worker.lock().unwrap_or_else(|e| e.into_inner()).logs.join("\n");
                    ui.ctx().copy_text(joined);
                    *toast_out = Some("Copied runtime log to clipboard.".into());
                }
            });
        });
        ui.add_space(6.0);
        let h = cfg.log_panel_height.clamp(140.0, 620.0);
        Frame::new()
            .fill(pal.bg_sidebar)
            .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.5)))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_height(h);
                ScrollArea::vertical()
                    .id_salt("adv_logs_scroll")
                    .min_scrolled_height(h)
                    .max_height(h)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        let logs = worker.lock().unwrap_or_else(|e| e.into_inner()).logs.clone();
                        for line in &logs {
                            ui.label(RichText::new(line).monospace().size(11.5).color(pal.text));
                        }
                    });
            });

        let (grip_r, grip_resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), Sense::drag());
        if grip_resp.hovered() || grip_resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        if grip_resp.dragged() {
            let delta_y = ui.ctx().input(|i| i.pointer.delta().y);
            cfg.log_panel_height = (cfg.log_panel_height + delta_y).clamp(140.0, 620.0);
        }
        let grip_col = if grip_resp.hovered() || grip_resp.dragged() { pal.pink } else { pal.border.gamma_multiply(0.75) };
        ui.painter().line_segment(
            [Pos2::new(grip_r.center().x - 26.0, grip_r.center().y), Pos2::new(grip_r.center().x + 26.0, grip_r.center().y)],
            Stroke::new(2.0_f32, grip_col),
        );
    });
}
