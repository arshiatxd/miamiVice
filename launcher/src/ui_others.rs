use std::sync::{Arc, Mutex};

use egui::{
    Align, CornerRadius, Frame, Layout, Margin, Pos2, ProgressBar, RichText, ScrollArea, Sense,
    Stroke, Ui, Vec2,
};

use crate::config::LauncherConfig;
use crate::gpu::{GpuVendor, HardwareInfo};
use crate::runner::{
    CacheStats, WorkerState, logs_dir, open_folder, spawn_desktop_shortcut, spawn_export_diagnostics,
};
use crate::theme::{Palette, helper_text, rounded_card, save_apply_btn, section_header, soft_btn};
use crate::updater::{UpdateState, UpdateStatus, launch_apply_target, spawn_update_check, spawn_update_download};

// --- Others & Runtime Log Panel ---
/// Renders launcher shortcuts, F2 trainer toggle, diagnostics bundle export, and resizable runtime logs.
pub fn draw_others_panel(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    nvidia_stats: &CacheStats,
    amd_stats: &CacheStats,
    worker: &Arc<Mutex<WorkerState>>,
    updater: &Arc<Mutex<UpdateState>>,
    diag_expanded: &mut bool,
    on_replay_tour: &mut bool,
    on_save_apply: &mut bool,
    toast_out: &mut Option<String>,
) {
    rounded_card(ui, pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Launcher, Shortcuts & Mod Menu").size(14.5).strong().color(pal.pink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(save_apply_btn(pal)).clicked() {
                    *on_save_apply = true;
                }
            });
        });
        ui.add_space(4.0);
        ui.checkbox(&mut cfg.enable_mod_menu, "Enable In-Game Mod Menu Overlay (F2)");
        ui.checkbox(&mut cfg.close_on_launch, "Minimize / close launcher after launching game");
        ui.checkbox(&mut cfg.preload_before_launch, "Verify shaders automatically before launch");

        ui.add_space(8.0);
        let shortcut_res = worker.lock().unwrap_or_else(|e| e.into_inner()).shortcut_result.clone();
        let upd_status = updater.lock().map(|g| g.status.clone()).unwrap_or(UpdateStatus::Idle);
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
            if let Some(Ok(_)) = &shortcut_res {
                ui.label(RichText::new("Shortcut saved on Desktop").size(12.0).color(pal.cyan));
            } else if let Some(Err(err)) = &shortcut_res {
                ui.label(RichText::new(format!("Shortcut error: {err}")).size(11.5).color(pal.coral));
            }
        });

        match upd_status {
            UpdateStatus::Checking => {
                ui.add_space(6.0);
                ui.label(RichText::new("Checking GitHub for updates...").size(12.0).color(pal.text_muted));
            }
            UpdateStatus::UpToDate => {
                ui.add_space(6.0);
                ui.label(RichText::new(format!("You are on the latest version (v{}).", env!("CARGO_PKG_VERSION"))).size(12.0).color(pal.cyan));
            }
            UpdateStatus::Available(release) => {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("Update v{} available!", release.version)).size(12.0).color(pal.peach));
                    if ui.add(soft_btn("Details", pal)).clicked()
                        && let Ok(mut st) = updater.lock()
                    {
                        st.dismissed = false;
                        st.popup_open = true;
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
                ui.label(RichText::new(err).size(11.5).color(pal.coral));
            }
            UpdateStatus::Idle => {}
        }
        let _ = GpuVendor::Nvidia;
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
            ui.checkbox(&mut cfg.use_diag_build, "Use diagnostics build (MiamiViceRuntime-diag.exe / target/diag/MiamiViceRuntime.exe)");
            ui.checkbox(&mut cfg.dred, "Enable D3D12 DRED breadcrumbs");
            ui.checkbox(&mut cfg.gpu_timing, "Enable GPU pass timing counters");
            ui.checkbox(&mut cfg.timer_log, "Log frame pacing telemetry");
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
