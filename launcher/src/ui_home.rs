use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Layout, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, Ui, Vec2,
};

use crate::config::{
    DisplayMode, DisplayResolution, FRAME_LOCK_MAX_CAP, FRAME_LOCK_UNLIMITED, FRAME_LOCK_VSYNC,
    FrameGenChoice, HardwarePreset, LauncherConfig, UpscaleQuality, UpscalerChoice, VendorCacheMode,
    frame_lock_label,
};
use crate::gpu::{GpuVendor, HardwareInfo};
use crate::nvheap::HeapStatus;
use crate::preflight::{PreflightCode, PreflightWarning};
use crate::runner::{ActiveTask, WorkerState, scan_cache_stats, spawn_game, stop_worker_process};
use crate::theme::{Palette, draw_task_action_icons, primary_btn, save_apply_btn, soft_btn};
use crate::tour::TourAnchors;
use crate::ui_perf::draw_tommy_progress;
use crate::updater::{GITHUB_REPO_URL, UpdateStatus, launch_apply_target, open_url, sanitize_ui_text, spawn_update_download};

// --- Home Actions ---
/// Outputs triggered by the Home screen (start shader task, update toast, save settings).
#[derive(Default)]
pub struct HomeFrameActions {
    pub start_shader_task: Option<(&'static str, GpuVendor)>,
    pub resume_pending: bool,
    pub toast: Option<String>,
    pub save_requested: bool,
    pub revert_requested: bool,
    pub close_or_tray_requested: bool,
    pub refresh_game: bool,
    pub fix_heap: bool,
    pub refresh_cache: bool,
}

// --- Home Screen Renderer ---
/// Renders the animated Vice sunset backdrop, update banner, preflight warning strip, progress bar, and Play/Gear dock.
#[allow(clippy::too_many_arguments)]
pub fn draw_home_panel(
    ctx: &egui::Context,
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    saved_cfg: &LauncherConfig,
    rtl: bool,
    hw: &HardwareInfo,
    heap: &HeapStatus,
    worker: &Arc<Mutex<WorkerState>>,
    updater: &Arc<Mutex<crate::updater::UpdateState>>,
    bg_tex: Option<&TextureHandle>,
    tommy_tex: Option<&TextureHandle>,
    frame_tick: u32,
    demo_progress: Option<f32>,
    ui_progress: &mut f32,
    quick_popup_open: &mut bool,
    upd_notes_expanded: &mut bool,
    preflight_expanded: &mut bool,
    preflight_dismissed: &mut bool,
    status_toast: &str,
    anchors: &mut TourAnchors,
) -> HomeFrameActions {
    let mut actions = HomeFrameActions::default();
    let full = ui.max_rect();
    ui.set_clip_rect(full);

    if let Some(tex) = bg_tex {
        let tex_sz = tex.size_vec2();
        let scale = (full.width() / tex_sz.x.max(1.0)).max(full.height() / tex_sz.y.max(1.0));
        let img_rect = Rect::from_center_size(full.center(), tex_sz * scale);
        ui.painter().image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    let veil = if pal.dark {
        Color32::from_rgba_unmultiplied(22, 9, 42, 96)
    } else {
        Color32::from_rgba_unmultiplied(255, 232, 224, 34)
    };
    ui.painter().rect_filled(full, 0.0, veil);

    let scrim_top = full.bottom() - 104.0;
    let bot_col = if pal.dark {
        Color32::from_rgba_unmultiplied(18, 7, 34, 130)
    } else {
        Color32::from_rgba_unmultiplied(255, 226, 214, 110)
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(Pos2::new(full.left(), scrim_top), Color32::TRANSPARENT);
    mesh.colored_vertex(Pos2::new(full.right(), scrim_top), Color32::TRANSPARENT);
    mesh.colored_vertex(Pos2::new(full.right(), full.bottom()), bot_col);
    mesh.colored_vertex(Pos2::new(full.left(), full.bottom()), bot_col);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));

    // --- Home Update Overlay ---
    // Keeps the non-blocking top update banner on the Home tab without a modal popup over other tabs.
    let (upd_status, upd_dismissed) = {
        let st = updater.lock().unwrap_or_else(|e| e.into_inner());
        (st.status.clone(), st.dismissed)
    };
    let upd_banner_visible = !upd_dismissed
        && !matches!(upd_status, UpdateStatus::Idle | UpdateStatus::Checking | UpdateStatus::UpToDate);
    let mut upd_progress: Option<(f32, String)> = None;
    if !upd_dismissed {
        let faded = if pal.dark {
            Color32::from_rgba_unmultiplied(214, 214, 224, 168)
        } else {
            Color32::from_rgba_unmultiplied(64, 58, 76, 178)
        };
        let btn_fill = if pal.dark {
            Color32::from_rgba_unmultiplied(210, 210, 222, 24)
        } else {
            Color32::from_rgba_unmultiplied(64, 58, 76, 22)
        };
        let btn_stroke = Color32::from_rgba_unmultiplied(faded.r(), faded.g(), faded.b(), 54);
        let banner_rect = Rect::from_min_size(
            Pos2::new(full.left() + 20.0, full.top() + 14.0),
            Vec2::new((full.width() - 40.0).max(260.0), 30.0),
        );
        match upd_status {
            UpdateStatus::Available(release) => {
                let release_ver = release.version.clone();
                let release_url = release.html_url.clone();
                let release_notes = crate::updater::sanitize_ui_text(release.notes.trim());
                let mut b_ui = ui.new_child(egui::UiBuilder::new().max_rect(banner_rect).layout(Layout::left_to_right(Align::Center)));
                // Vector notice icon badge + version label.
                let (badge_rect, _) = b_ui.allocate_exact_size(Vec2::new(16.0, 16.0), egui::Sense::hover());
                b_ui.painter().circle_stroke(badge_rect.center(), 7.0, Stroke::new(1.3_f32, faded));
                b_ui.painter().text(badge_rect.center(), egui::Align2::CENTER_CENTER, "!", FontId::proportional(11.0), faded);
                b_ui.label(RichText::new(format!("Update available (v{release_ver})")).size(12.5).color(faded));

                // Faint down-arrow toggle for inline patch notes dropdown.
                let (arrow_rect, arrow_resp) = b_ui.allocate_exact_size(Vec2::new(22.0, 22.0), egui::Sense::click());
                let arrow_alpha = if arrow_resp.hovered() || *upd_notes_expanded { 0.85 } else { 0.42 };
                let arrow_col = faded.gamma_multiply(arrow_alpha);
                if arrow_resp.hovered() || *upd_notes_expanded {
                    b_ui.painter().rect_filled(arrow_rect, CornerRadius::same(4), btn_fill);
                }
                let cx = arrow_rect.center().x;
                let cy = arrow_rect.center().y;
                if *upd_notes_expanded {
                    b_ui.painter().line_segment([Pos2::new(cx - 4.5, cy + 2.0), Pos2::new(cx, cy - 2.5)], Stroke::new(1.5_f32, arrow_col));
                    b_ui.painter().line_segment([Pos2::new(cx, cy - 2.5), Pos2::new(cx + 4.5, cy + 2.0)], Stroke::new(1.5_f32, arrow_col));
                } else {
                    b_ui.painter().line_segment([Pos2::new(cx - 4.5, cy - 2.0), Pos2::new(cx, cy + 2.5)], Stroke::new(1.5_f32, arrow_col));
                    b_ui.painter().line_segment([Pos2::new(cx, cy + 2.5), Pos2::new(cx + 4.5, cy - 2.0)], Stroke::new(1.5_f32, arrow_col));
                }
                if arrow_resp
                    .on_hover_text(if *upd_notes_expanded { "Hide patch notes" } else { "Show patch notes for this update" })
                    .clicked()
                {
                    *upd_notes_expanded = !*upd_notes_expanded;
                }

                let dl_lbl = if release.download_url.is_some() { "Download Now" } else { "Download on GitHub" };
                let dl = egui::Button::new(RichText::new(dl_lbl).size(11.5).color(faded))
                    .fill(btn_fill)
                    .stroke(Stroke::new(1.0_f32, btn_stroke))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(92.0, 23.0));
                if b_ui.add(dl).clicked() {
                    *upd_notes_expanded = false;
                    spawn_update_download(Arc::clone(updater), release, cfg.runtime_dir.clone(), Some(ctx.clone()));
                }
                let notes_btn = egui::Button::new(RichText::new(crate::i18n::translate_ui("GitHub")).size(11.5).color(faded))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, btn_stroke))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(58.0, 23.0));
                if b_ui.add(notes_btn).on_hover_text(crate::i18n::translate_ui("Open full release page on GitHub")).clicked() {
                    open_url(&release_url);
                }
                let later = egui::Button::new(RichText::new(crate::i18n::translate_ui("Later")).size(11.5).color(faded))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, btn_stroke))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(48.0, 23.0));
                if b_ui.add(later).clicked() {
                    *upd_notes_expanded = false;
                    let mut st = updater.lock().unwrap_or_else(|e| e.into_inner());
                    st.dismissed = true;
                }

                if *upd_notes_expanded {
                    let drop_w = banner_rect.width().min(540.0);
                    let drop_rect = Rect::from_min_size(
                        Pos2::new(banner_rect.left(), banner_rect.bottom() + 6.0),
                        Vec2::new(drop_w, 212.0),
                    );
                    let drop_bg = if pal.dark {
                        Color32::from_rgba_unmultiplied(18, 12, 34, 235)
                    } else {
                        Color32::from_rgba_unmultiplied(249, 246, 255, 240)
                    };
                    ui.painter().rect(
                        drop_rect,
                        CornerRadius::same(8),
                        drop_bg,
                        Stroke::new(1.0_f32, btn_stroke),
                        egui::StrokeKind::Inside,
                    );
                    let mut d_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(drop_rect.shrink2(Vec2::new(12.0, 10.0)))
                            .layout(Layout::top_down(Align::LEFT)),
                    );
                    d_ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Patch Notes -- v{release_ver}"))
                                .size(12.5)
                                .strong()
                                .color(if pal.dark { pal.cyan } else { pal.purple }),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Close").clicked() {
                                *upd_notes_expanded = false;
                            }
                            if ui.small_button("Open on GitHub").clicked() {
                                open_url(&release_url);
                            }
                        });
                    });
                    d_ui.add_space(4.0);
                    let body = if release_notes.is_empty() {
                        "No release notes were published for this release. Click Open on GitHub to view full details."
                            .to_owned()
                    } else {
                        release_notes
                    };
                    egui::ScrollArea::vertical()
                        .id_salt("home_update_patch_notes")
                        .max_height(164.0)
                        .auto_shrink([false, false])
                        .show(&mut d_ui, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(body).size(12.0).color(pal.text))
                                    .wrap(),
                            );
                        });
                }
            }
            UpdateStatus::Downloading { version, progress, status } => {
                ctx.request_repaint_after(Duration::from_millis(80));
                upd_progress = Some((progress, status));
                let mut b_ui = ui.new_child(egui::UiBuilder::new().max_rect(banner_rect).layout(Layout::left_to_right(Align::Center)));
                b_ui.label(RichText::new(format!("Downloading update v{version} ({:.0}%)...", progress * 100.0)).size(12.5).color(faded));
            }
            UpdateStatus::ReadyToApply { version, apply_target, is_exe_script } => {
                let mut b_ui = ui.new_child(egui::UiBuilder::new().max_rect(banner_rect).layout(Layout::left_to_right(Align::Center)));
                b_ui.label(RichText::new(format!("Update v{version} downloaded")).size(12.5).color(faded));
                let apply_btn = egui::Button::new(RichText::new(if is_exe_script { "Restart & Apply" } else { "Open Update" }).size(11.5).color(faded))
                    .fill(btn_fill)
                    .stroke(Stroke::new(1.0_f32, btn_stroke))
                    .corner_radius(CornerRadius::same(5));
                if b_ui.add(apply_btn).clicked() && launch_apply_target(&apply_target, is_exe_script) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                let later = egui::Button::new(RichText::new(crate::i18n::translate_ui("Later")).size(11.5).color(faded))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, btn_stroke))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(50.0, 23.0));
                if b_ui.add(later).clicked() {
                    let mut st = updater.lock().unwrap_or_else(|e| e.into_inner());
                    st.dismissed = true;
                }
            }
            UpdateStatus::Failed(err) => {
                let mut b_ui = ui.new_child(egui::UiBuilder::new().max_rect(banner_rect).layout(Layout::left_to_right(Align::Center)));
                b_ui.label(RichText::new(sanitize_ui_text(&err)).size(12.0).color(faded));
                let rel_btn = egui::Button::new(RichText::new(crate::i18n::translate_ui("Releases")).size(11.5).color(faded))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, btn_stroke))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(64.0, 23.0));
                if b_ui.add(rel_btn).clicked() {
                    open_url(&format!("{GITHUB_REPO_URL}/releases/latest"));
                }
                let dismiss = egui::Button::new(RichText::new(crate::i18n::translate_ui("Dismiss")).size(11.5).color(faded))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, btn_stroke))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(58.0, 23.0));
                if b_ui.add(dismiss).clicked() {
                    let mut st = updater.lock().unwrap_or_else(|e| e.into_inner());
                    st.dismissed = true;
                }
            }
            UpdateStatus::Idle | UpdateStatus::Checking | UpdateStatus::UpToDate => {}
        }
    }

    // --- Home Client-Preflight Overlay Strip ---
    // Faint, non-blocking top-right warning strip matching `@preflight-overlay` codes & remediation hints.
    if !*preflight_dismissed {
        let warnings = crate::preflight::collect_warnings(cfg, hw, heap);
        if !warnings.is_empty() {
            draw_home_preflight_strip(
                ui,
                pal,
                cfg,
                hw,
                full,
                upd_banner_visible,
                &warnings,
                preflight_expanded,
                preflight_dismissed,
                &mut actions,
            );
        }
    }

    let (busy, paused, active_task, progress, status_txt) = {
        let st = worker.lock().unwrap_or_else(|e| e.into_inner());
        (st.busy, st.paused, st.active_task, st.progress, st.status.clone())
    };
    let active_progress = if let Some((p, ref s)) = upd_progress {
        Some((p, s.as_str()))
    } else if busy {
        Some((progress.clamp(0.02, 1.0), status_txt.as_str()))
    } else if let Some(dp) = demo_progress {
        Some((dp, "Preloading shaders & warm cache (ETA ~1m 40s)"))
    } else {
        None
    };

    let resume_pending = !busy && !cfg.pending_shader_task.is_empty();
    let play_size = Vec2::new(164.0, 48.0);
    let gear_size = Vec2::new(46.0, 48.0);
    let play_rect = if rtl {
        Rect::from_min_size(Pos2::new(full.left() + 26.0, full.bottom() - 24.0 - play_size.y), play_size)
    } else {
        Rect::from_min_size(
            Pos2::new(full.right() - 26.0 - play_size.x, full.bottom() - 24.0 - play_size.y),
            play_size,
        )
    };
    anchors.home_play_btn = Some(play_rect);
    let gear_rect = if rtl {
        Rect::from_min_size(Pos2::new(play_rect.right() + 10.0, play_rect.top()), gear_size)
    } else {
        Rect::from_min_size(Pos2::new(play_rect.left() - 10.0 - gear_size.x, play_rect.top()), gear_size)
    };

    if let Some((pct, msg)) = active_progress {
        if (*ui_progress - pct).abs() > 0.002 {
            *ui_progress += (pct - *ui_progress) * 0.18;
            ctx.request_repaint_after(Duration::from_millis(16));
        } else {
            *ui_progress = pct;
        }
        let max_bar_w = if rtl {
            (full.right() - gear_rect.right() - 108.0).clamp(220.0, 520.0)
        } else {
            (gear_rect.left() - full.left() - 108.0).clamp(220.0, 520.0)
        };
        let bar_x = if rtl { full.right() - 26.0 - max_bar_w } else { full.left() + 26.0 };
        let bar_rect = Rect::from_min_size(
            Pos2::new(bar_x, full.bottom() - 102.0),
            Vec2::new(max_bar_w, 84.0),
        );
        let is_running = (busy && !paused) || (demo_progress.is_some_and(|p| p > 0.0 && p < 0.999) && !paused);
        let track_y = draw_tommy_progress(ui, pal, tommy_tex, frame_tick, bar_rect, *ui_progress, msg, is_running);

        if (busy && active_task != ActiveTask::GameRunning) || demo_progress.is_some() {
            let (p_x, c_x) = if rtl {
                (bar_rect.left() - 56.0, bar_rect.left() - 26.0)
            } else {
                (bar_rect.right() + 26.0, bar_rect.right() + 56.0)
            };
            let (p_click, c_click) = draw_task_action_icons(
                ui,
                pal,
                Pos2::new(p_x, track_y),
                Pos2::new(c_x, track_y),
                10.5,
                paused,
                busy,
            );
            if p_click {
                stop_worker_process(worker, true);
            }
            if c_click {
                stop_worker_process(worker, false);
            }
        }
    } else {
        *ui_progress = 0.0;
        if resume_pending {
            ui.painter().text(
                Pos2::new(
                    if rtl { full.right() - 26.0 } else { full.left() + 26.0 },
                    if status_toast.is_empty() { full.bottom() - 28.0 } else { full.bottom() - 54.0 },
                ),
                if rtl { egui::Align2::RIGHT_CENTER } else { egui::Align2::LEFT_CENTER },
                format!("Shader caching paused ({}) · click Play to resume", cfg.pending_shader_task),
                FontId::proportional(11.0),
                if pal.dark { pal.peach } else { pal.text },
            );
        }

        if !status_toast.is_empty() {
            ui.painter().text(
                Pos2::new(
                    if rtl { full.right() - 26.0 } else { full.left() + 26.0 },
                    full.bottom() - 32.0,
                ),
                if rtl { egui::Align2::RIGHT_CENTER } else { egui::Align2::LEFT_CENTER },
                status_toast,
                FontId::proportional(13.0),
                if pal.dark { pal.peach } else { pal.text },
            );
        }
    }

    let gear_resp = ui.allocate_rect(gear_rect, Sense::click());
    let gear_active = *quick_popup_open || gear_resp.hovered();
    let gear_bg = if pal.dark {
        if gear_active { Color32::from_rgba_unmultiplied(245, 245, 255, 38) } else { Color32::from_rgba_unmultiplied(20, 12, 34, 88) }
    } else if gear_active {
        Color32::from_rgba_unmultiplied(54, 42, 74, 38)
    } else {
        Color32::from_rgba_unmultiplied(255, 252, 250, 125)
    };
    ui.painter().rect(
        gear_rect,
        CornerRadius::same(8),
        gear_bg,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, if gear_active { 110 } else { 48 })),
        egui::StrokeKind::Inside,
    );
    paint_gear_icon(
        ui.painter(),
        gear_rect.center(),
        9.2,
        if pal.dark { Color32::WHITE } else { pal.text },
    );
    if gear_resp.on_hover_text(crate::i18n::translate_ui("Quick Settings")).clicked() {
        *quick_popup_open = !*quick_popup_open;
    }

    let can_stop_game = busy && active_task == ActiveTask::GameRunning;
    let play_resp = ui.allocate_rect(play_rect, if !busy || can_stop_game { Sense::click() } else { Sense::hover() });
    let close_hover_t = ctx.animate_bool_with_time(
        egui::Id::new("play_close_game_anim"),
        can_stop_game && play_resp.hovered(),
        0.16,
    );
    if !busy && play_resp.hovered() {
        ui.painter().rect_filled(play_rect.expand(3.0), CornerRadius::same(10), pal.pink.gamma_multiply(0.28));
    } else if can_stop_game && close_hover_t > 0.01 {
        let glow = Color32::from_rgb(245, 72, 92).gamma_multiply(0.28 * close_hover_t);
        ui.painter().rect_filled(play_rect.expand(3.0 * close_hover_t), CornerRadius::same(10), glow);
    }

    let btn_fill = if can_stop_game {
        let base = pal.card_alt;
        let red_fill = Color32::from_rgb(138, 24, 42);
        Color32::from_rgb(
            (base.r() as f32 + (red_fill.r() as f32 - base.r() as f32) * close_hover_t) as u8,
            (base.g() as f32 + (red_fill.g() as f32 - base.g() as f32) * close_hover_t) as u8,
            (base.b() as f32 + (red_fill.b() as f32 - base.b() as f32) * close_hover_t) as u8,
        )
    } else if busy {
        pal.card_alt
    } else if play_resp.hovered() {
        pal.pink
    } else {
        pal.coral
    };
    let btn_stroke = if can_stop_game && close_hover_t > 0.1 {
        Color32::from_rgb(245, 92, 108)
    } else if can_stop_game {
        pal.cyan.gamma_multiply(0.65)
    } else if play_resp.hovered() {
        pal.peach
    } else {
        pal.pink
    };
    ui.painter().rect(
        play_rect,
        CornerRadius::same(8),
        btn_fill,
        Stroke::new(1.4_f32, btn_stroke),
        egui::StrokeKind::Inside,
    );
    let tri_c = Pos2::new(play_rect.left() + 34.0, play_rect.center().y);
    if can_stop_game && close_hover_t >= 0.45 {
        let stop_r = Rect::from_center_size(tri_c, Vec2::splat(11.0));
        ui.painter().rect_filled(stop_r, CornerRadius::same(2), Color32::WHITE);
    } else {
        let tri = vec![
            Pos2::new(tri_c.x - 4.7, tri_c.y - 7.2),
            Pos2::new(tri_c.x + 6.8, tri_c.y),
            Pos2::new(tri_c.x - 4.7, tri_c.y + 7.2),
        ];
        ui.painter().add(egui::Shape::convex_polygon(tri, Color32::WHITE, Stroke::NONE));
    }

    let play_label = if paused {
        "Paused..."
    } else if can_stop_game {
        if close_hover_t >= 0.45 { "Close Game" } else { "Running" }
    } else if busy {
        match active_task {
            ActiveTask::CompilingShaders => "Compiling...",
            ActiveTask::WarmingPsos => "Warming...",
            ActiveTask::InstallingSdk => "Installing SDK...",
            ActiveTask::BuildingLayout => "Building layout...",
            ActiveTask::UnpackingArchives => "Unpacking...",
            ActiveTask::GameRunning | ActiveTask::Idle => "Running",
        }
    } else if resume_pending {
        "Resume"
    } else {
        "Play"
    };
    let play_font = FontId::new(if play_label.len() > 9 { 18.5 } else { 26.0 }, FontFamily::Name("play_vice".into()));
    let label_pos = Pos2::new(play_rect.center().x + 12.0, play_rect.center().y - 1.0);
    ui.painter().text(label_pos + Vec2::new(1.5, 1.5), egui::Align2::CENTER_CENTER, play_label, play_font.clone(), Color32::from_rgba_unmultiplied(18, 6, 30, 120));
    ui.painter().text(label_pos, egui::Align2::CENTER_CENTER, play_label, play_font, Color32::WHITE);

    let play_clicked = play_resp.clicked();
    if can_stop_game {
        play_resp.on_hover_text(crate::i18n::translate_ui("Click to close the running game"));
    }
    if can_stop_game && play_clicked {
        stop_worker_process(worker, false);
        actions.toast = Some("Closing game...".into());
    } else if busy && active_task == ActiveTask::InstallingSdk && play_clicked {
        worker.lock().unwrap_or_else(|e| e.into_inner()).launch_after_compile = true;
        actions.toast = Some("Play queued: the game starts when the SDK install finishes or is cancelled.".into());
    } else if !busy && play_clicked {
        if resume_pending {
            actions.resume_pending = true;
            actions.toast = Some("Resuming shader caching...".into());
        } else {
            let mut game_ready = !cfg.game_exe.trim().is_empty()
                && std::path::Path::new(&cfg.game_exe).is_file();
            if !game_ready {
                if let Some(dir) = rfd::FileDialog::new()
                    .set_title("Select Game Folder (containing game_scarlett_master.exe)")
                    .pick_folder()
                {
                    if let Some(found) = crate::gpu::locate_game_exe_in_dir(&dir) {
                        cfg.game_exe = found.to_string_lossy().into_owned();
                        actions.refresh_game = true;
                        actions.save_requested = true;
                        game_ready = true;
                    } else {
                        actions.toast = Some(
                            "game_scarlett_master.exe was not found in the selected folder."
                                .into(),
                        );
                    }
                }
            }
            if game_ready {
                let active_vendor = if hw.vendor == GpuVendor::Amd { GpuVendor::Amd } else { GpuVendor::Nvidia };
                if cfg.cache_root.trim().is_empty() {
                    if let Some(folder) = rfd::FileDialog::new().set_title("Select Shader Cache Folder").pick_folder() {
                        cfg.cache_root = folder.to_string_lossy().into_owned();
                        actions.save_requested = true;
                        worker.lock().unwrap_or_else(|e| e.into_inner()).launch_after_compile = true;
                        actions.start_shader_task = Some(("preload", active_vendor));
                    }
                } else {
                    let stats = scan_cache_stats(&cfg.effective_cache_dir(hw));
                    let cur_fp = cfg.shader_source_fingerprint(hw);
                    let shaders_missing = stats.shader_files < 25_000;
                    let shaders_changed = !cfg.last_shader_fingerprint.is_empty() && cfg.last_shader_fingerprint != cur_fp;
                    if shaders_missing || shaders_changed {
                        worker.lock().unwrap_or_else(|e| e.into_inner()).launch_after_compile = true;
                        actions.toast = Some(if shaders_missing {
                            "Shader cache incomplete — compiling before launch...".into()
                        } else {
                            "Shader changes detected — recompiling before launch...".into()
                        });
                        actions.start_shader_task = Some(("preload", active_vendor));
                    } else {
                        if cfg.last_shader_fingerprint.is_empty() {
                            cfg.last_shader_fingerprint = cur_fp;
                        }
                        actions.save_requested = true;
                        spawn_game(cfg.clone(), hw.clone(), Arc::clone(worker));
                        if cfg.close_on_launch {
                            actions.close_or_tray_requested = true;
                        }
                    }
                }
            }
        }
    }

    let popup_anim = ctx.animate_bool_with_time(egui::Id::new("quick_popup_fade"), *quick_popup_open, 0.15);
    if popup_anim > 0.01 {
        let ease = 1.0 - (1.0 - popup_anim).powi(3);
        let pop_w = (full.width() - 36.0).clamp(360.0, 492.0);
        let pop_h = (full.height() - 88.0).clamp(360.0, 504.0);
        let pop_x = if rtl {
            play_rect.left().min(full.right() - pop_w - 18.0).max(full.left() + 18.0)
        } else {
            (play_rect.right() - pop_w).max(full.left() + 18.0)
        };
        let pop_pos = Pos2::new(
            pop_x,
            (play_rect.top() - 12.0 - pop_h + (1.0 - ease) * 10.0).max(full.top() + 12.0),
        );
        egui::Area::new(egui::Id::new("quick_settings_popup_area"))
            .order(egui::Order::Foreground)
            .fixed_pos(pop_pos)
            .interactable(*quick_popup_open)
            .show(ctx, |area_ui| {
                area_ui.set_opacity(ease);
                let (pop_rect, _) = area_ui.allocate_exact_size(Vec2::new(pop_w, pop_h), Sense::hover());
                draw_quick_popup(area_ui, pal, cfg, saved_cfg, hw, pop_rect, ease, quick_popup_open, &mut actions);
            });
    }

    actions
}

/// Renders a compact pill toggle button for Quick Settings segmented options.
fn quick_pill_btn(ui: &mut Ui, pal: &Palette, active: bool, text: &str, width: f32) -> egui::Response {
    let fill = if active { pal.pink } else { pal.card_alt };
    let txt_col = if active { Color32::WHITE } else { pal.text_muted };
    let stroke = if active {
        Stroke::new(1.0_f32, pal.cyan.gamma_multiply(0.45))
    } else {
        Stroke::new(1.0_f32, pal.border.gamma_multiply(0.75))
    };
    ui.add_sized(
        [width, 26.0],
        egui::Button::new(RichText::new(text).size(12.0).strong().color(txt_col))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(6)),
    )
}

/// Renders an inline pill switch matching launcher toggle controls inside Quick Settings.
fn quick_toggle_switch(ui: &mut Ui, pal: &Palette, locked: bool, value: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (pill_rect, pill_resp) = ui.allocate_exact_size(Vec2::new(38.0, 20.0), Sense::click());
        if !locked && pill_resp.clicked() {
            *value = !*value;
            changed = true;
        }
        let track_col = if *value {
            pal.toggle_pink
        } else if pal.dark {
            Color32::from_rgba_unmultiplied(156, 138, 174, 150)
        } else {
            Color32::from_rgb(198, 178, 188)
        };
        let draw_track = if locked { track_col.gamma_multiply(0.55) } else { track_col };
        ui.painter().rect_filled(pill_rect, CornerRadius::same(10), draw_track);
        ui.painter().rect_stroke(
            pill_rect,
            CornerRadius::same(10),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 95)),
            egui::StrokeKind::Inside,
        );
        let knob_x = if *value { pill_rect.right() - 9.5 } else { pill_rect.left() + 9.5 };
        ui.painter().circle_filled(Pos2::new(knob_x, pill_rect.center().y), 6.2, Color32::WHITE);
        let lbl = if locked { "Off (No DXR)" } else if *value { "On" } else { "Off" };
        let lbl_col = if locked { pal.text_muted.gamma_multiply(0.7) } else if *value { pal.text } else { pal.text_muted };
        ui.label(RichText::new(lbl).size(12.5).color(lbl_col));
    });
    changed
}

/// Renders the expanded Home Quick Settings popover above the Play dock.
#[allow(clippy::too_many_arguments)]
fn draw_quick_popup(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    saved_cfg: &LauncherConfig,
    hw: &HardwareInfo,
    rect: Rect,
    alpha_t: f32,
    quick_popup_open: &mut bool,
    actions: &mut HomeFrameActions,
) {
    let dirty = cfg.preset != saved_cfg.preset
        || cfg.custom_console_series_x != saved_cfg.custom_console_series_x
        || cfg.display_mode != saved_cfg.display_mode
        || cfg.resolution != saved_cfg.resolution
        || cfg.frame_lock != saved_cfg.frame_lock
        || cfg.upscaler != saved_cfg.upscaler
        || cfg.upscale_quality != saved_cfg.upscale_quality
        || cfg.frame_gen != saved_cfg.frame_gen
        || cfg.frame_gen_multiplier != saved_cfg.frame_gen_multiplier
        || cfg.ray_tracing != saved_cfg.ray_tracing
        || cfg.reflex_mode != saved_cfg.reflex_mode
        || cfg.vendor_cache_mode != saved_cfg.vendor_cache_mode;

    let shadow = Color32::from_rgba_unmultiplied(12, 4, 24, (130.0 * alpha_t) as u8);
    ui.painter().rect_filled(rect.translate(Vec2::new(0.0, 5.0)).expand(2.0), CornerRadius::same(12), shadow);
    ui.painter().rect(
        rect,
        CornerRadius::same(10),
        pal.card.gamma_multiply(if pal.dark { 0.97 } else { 0.99 }),
        Stroke::new(1.5_f32, pal.border),
        egui::StrokeKind::Inside,
    );

    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(16.0)).layout(Layout::top_down(Align::LEFT)));
    child.horizontal(|ui| {
        ui.label(RichText::new(crate::i18n::translate_ui("Quick Settings")).size(16.5).strong().color(pal.pink));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let x_btn = egui::Button::new(RichText::new(crate::i18n::translate_ui("x")).size(14.0).strong().color(pal.text))
                .fill(pal.coral.gamma_multiply(0.35))
                .stroke(Stroke::new(1.0_f32, pal.border))
                .min_size(Vec2::splat(26.0))
                .corner_radius(CornerRadius::same(6));
            if ui.add(x_btn).clicked() {
                *quick_popup_open = false;
            }
            ui.add_space(6.0);
            if ui.add(primary_btn("Auto-Optimize", pal)).clicked() {
                let (sl_ok, fsr_ok) = cfg.sdk_presence();
                actions.toast = Some(cfg.apply_auto_optimize(hw, sl_ok, fsr_ok));
            }
        });
    });

    child.add_space(6.0);
    child.separator();
    child.add_space(6.0);

    // Reserve dedicated footer space so scrollable controls never collide with bottom action buttons.
    let footer_h = 42.0_f32;
    let scroll_h = (child.available_height() - footer_h).max(160.0);
    let inner_w = child.available_width();
    let label_w = 124.0_f32;
    let ctrl_w = (inner_w - label_w - 20.0).clamp(210.0, 314.0);

    egui::ScrollArea::vertical()
        .id_salt("quick_popup_scroll")
        .max_height(scroll_h)
        .min_scrolled_height(scroll_h)
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            egui::Grid::new("quick_popup_grid")
                .num_columns(2)
                .spacing([12.0, 9.0])
                .min_col_width(label_w)
                .show(ui, |ui| {
                    ui.label(RichText::new(crate::i18n::translate_ui("Preset")).color(pal.text_muted));
                    let mut chosen = cfg.preset;
                    egui::ComboBox::from_id_salt("pop_preset").width(ctrl_w).selected_text(chosen.label()).show_ui(ui, |ui| {
                        for p in HardwarePreset::ALL {
                            ui.selectable_value(&mut chosen, p, p.label());
                        }
                    });
                    if chosen != cfg.preset {
                        cfg.apply_preset(chosen, hw);
                    }
                    ui.end_row();

                    ui.label(RichText::new(crate::i18n::translate_ui("Console Profile")).color(pal.text_muted));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let half_w = ((ctrl_w - 6.0) * 0.5).floor();
                        let sx_active = cfg.effective_console_series_x();
                        if quick_pill_btn(ui, pal, sx_active, "Xbox Series X", half_w).clicked() && !sx_active {
                            cfg.custom_console_series_x = true;
                            cfg.preset = HardwarePreset::Custom;
                        }
                        if quick_pill_btn(ui, pal, !sx_active, "Xbox Series S", half_w).clicked() && sx_active {
                            cfg.custom_console_series_x = false;
                            cfg.preset = HardwarePreset::Custom;
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new(crate::i18n::translate_ui("Display Mode")).color(pal.text_muted));
                    egui::ComboBox::from_id_salt("pop_disp")
                        .width(ctrl_w)
                        .selected_text(match cfg.display_mode {
                            DisplayMode::Borderless => "Borderless Fullscreen",
                            DisplayMode::Windowed => "Windowed",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut cfg.display_mode, DisplayMode::Borderless, crate::i18n::translate_ui("Borderless Fullscreen"));
                            ui.selectable_value(&mut cfg.display_mode, DisplayMode::Windowed, crate::i18n::translate_ui("Windowed"));
                        });
                    ui.end_row();

                    ui.label(RichText::new(crate::i18n::translate_ui("Resolution")).color(pal.text_muted));
                    egui::ComboBox::from_id_salt("pop_res").width(ctrl_w).selected_text(cfg.resolution.label()).show_ui(ui, |ui| {
                        for &(w, h) in &hw.available_resolutions {
                            let r = DisplayResolution::new(w, h);
                            if ui.selectable_value(&mut cfg.resolution, r, r.label()).changed() {
                                cfg.preset = HardwarePreset::Custom;
                            }
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new(crate::i18n::translate_ui("Upscaler")).color(pal.text_muted));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let up_w = (ctrl_w * 0.52).floor();
                        let uq_w = (ctrl_w - up_w - 6.0).max(96.0);
                        egui::ComboBox::from_id_salt("pop_up").width(up_w).selected_text(cfg.upscaler.label()).show_ui(ui, |ui| {
                            for u in UpscalerChoice::ALL {
                                if ui.selectable_value(&mut cfg.upscaler, u, u.label()).changed() {
                                    cfg.preset = HardwarePreset::Custom;
                                }
                            }
                        });
                        let q_locked = cfg.upscaler == UpscalerChoice::Native;
                        if q_locked {
                            ui.disable();
                        }
                        egui::ComboBox::from_id_salt("pop_uq")
                            .width(uq_w)
                            .selected_text(if q_locked { "Locked" } else { cfg.upscale_quality.label() })
                            .show_ui(ui, |ui| {
                                for q in UpscaleQuality::ALL {
                                    if ui.selectable_value(&mut cfg.upscale_quality, q, q.label()).changed() {
                                        cfg.preset = HardwarePreset::Custom;
                                    }
                                }
                            });
                    });
                    ui.end_row();

                    ui.label(RichText::new(crate::i18n::translate_ui("Frame Generation")).color(pal.text_muted));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let pill_w = 40.0_f32;
                        let fg_w = (ctrl_w - pill_w * 3.0 - 16.0).max(136.0);
                        egui::ComboBox::from_id_salt("pop_fg").width(fg_w).selected_text(cfg.frame_gen.label()).show_ui(ui, |ui| {
                            for fg in FrameGenChoice::ALL {
                                if ui.selectable_value(&mut cfg.frame_gen, fg, fg.label()).changed() {
                                    cfg.preset = HardwarePreset::Custom;
                                }
                            }
                        });
                        let mult_locked = cfg.frame_gen == FrameGenChoice::Off;
                        if mult_locked {
                            ui.disable();
                        }
                        for m in [2u32, 3, 4] {
                            if quick_pill_btn(ui, pal, cfg.frame_gen_multiplier == m && !mult_locked, &format!("{m}x"), pill_w).clicked()
                                && cfg.frame_gen_multiplier != m
                            {
                                cfg.frame_gen_multiplier = m;
                                cfg.preset = HardwarePreset::Custom;
                            }
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new(crate::i18n::translate_ui("Ray Tracing")).color(pal.text_muted));
                    let rt_locked = !hw.dxr_supported;
                    if quick_toggle_switch(ui, pal, rt_locked, &mut cfg.ray_tracing) {
                        cfg.preset = HardwarePreset::Custom;
                    }
                    ui.end_row();

                    ui.label(RichText::new(crate::i18n::translate_ui("NVIDIA Reflex")).color(pal.text_muted));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let seg_w = ((ctrl_w - 10.0) / 3.0).floor();
                        for (val, lbl) in [("off", "Off"), ("on", "On"), ("boost", "Boost")] {
                            if quick_pill_btn(ui, pal, cfg.reflex_mode == val, lbl, seg_w).clicked() && cfg.reflex_mode != val {
                                cfg.reflex_mode = val.to_owned();
                                cfg.preset = HardwarePreset::Custom;
                            }
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new(crate::i18n::translate_ui("GPU Cache")).color(pal.text_muted));
                    egui::ComboBox::from_id_salt("pop_cache").width(ctrl_w).selected_text(cfg.vendor_cache_mode.label()).show_ui(ui, |ui| {
                        for m in [VendorCacheMode::AutoDetect, VendorCacheMode::Nvidia, VendorCacheMode::Amd] {
                            ui.selectable_value(&mut cfg.vendor_cache_mode, m, m.label());
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new(crate::i18n::translate_ui("Frame Lock")).color(pal.text_muted));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let slider_w = (ctrl_w - 76.0).max(120.0);
                        ui.spacing_mut().slider_width = slider_w;
                        let mut val = cfg.frame_lock.min(FRAME_LOCK_UNLIMITED) as f32;
                        if ui.add(egui::Slider::new(&mut val, 0.0..=(FRAME_LOCK_UNLIMITED as f32)).step_by(1.0).show_value(false)).changed() {
                            cfg.frame_lock = val.round() as u32;
                            cfg.preset = HardwarePreset::Custom;
                        }
                        let col = if cfg.frame_lock == FRAME_LOCK_VSYNC { pal.cyan } else if cfg.frame_lock > FRAME_LOCK_MAX_CAP { pal.peach } else { pal.pink };
                        ui.add_sized(
                            [68.0, 22.0],
                            egui::Label::new(RichText::new(frame_lock_label(cfg.frame_lock)).strong().color(col)),
                        );
                    });
                    ui.end_row();
                });
        });

    child.add_space(4.0);
    child.separator();
    child.add_space(6.0);
    child.horizontal(|ui| {
        if dirty {
            if ui
                .add(soft_btn("↺ Revert", pal))
                .on_hover_text(crate::i18n::translate_ui("Discard unsaved Quick Settings changes."))
                .clicked()
            {
                actions.revert_requested = true;
            }
        } else {
            ui.label(RichText::new(crate::i18n::translate_ui("All changes saved")).size(11.5).color(pal.text_muted));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(save_apply_btn(pal)).clicked() {
                actions.save_requested = true;
            }
        });
    });
}

/// Renders the faint top-right client-preflight strip and expandable remediation list on Home.
#[allow(clippy::too_many_arguments)]
fn draw_home_preflight_strip(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    full: Rect,
    upd_banner_visible: bool,
    warnings: &[PreflightWarning],
    expanded: &mut bool,
    dismissed: &mut bool,
    actions: &mut HomeFrameActions,
) {
    let faded = if pal.dark {
        Color32::from_rgba_unmultiplied(238, 212, 176, 178)
    } else {
        Color32::from_rgba_unmultiplied(92, 54, 42, 188)
    };
    let strip_bg = if pal.dark {
        Color32::from_rgba_unmultiplied(24, 14, 38, 152)
    } else {
        Color32::from_rgba_unmultiplied(255, 245, 236, 186)
    };
    let stroke_col = Color32::from_rgba_unmultiplied(faded.r(), faded.g(), faded.b(), 64);

    let count = warnings.len();
    let summary = if count == 1 {
        format!("Preflight: {}", warnings[0].title)
    } else {
        format!("{count} preflight warnings: {}", warnings[0].title)
    };
    let top_y = if upd_banner_visible && full.width() < 920.0 {
        full.top() + 48.0
    } else {
        full.top() + 14.0
    };
    let max_w = if upd_banner_visible && full.width() >= 920.0 {
        (full.width() - 520.0).clamp(240.0, 390.0)
    } else {
        (full.width() - 40.0).clamp(240.0, 420.0)
    };
    let strip_rect = Rect::from_min_size(
        Pos2::new(full.right() - 20.0 - max_w, top_y),
        Vec2::new(max_w, 28.0),
    );
    ui.painter().rect(
        strip_rect,
        CornerRadius::same(7),
        strip_bg,
        Stroke::new(1.0_f32, stroke_col),
        egui::StrokeKind::Inside,
    );

    let mut s_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(strip_rect.shrink2(Vec2::new(10.0, 2.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    let (dot_r, _) = s_ui.allocate_exact_size(Vec2::new(12.0, 14.0), Sense::hover());
    s_ui.painter().circle_filled(dot_r.center(), 3.8, faded);
    let toggle_resp = s_ui.add(
        egui::Button::new(RichText::new(summary).size(11.5).color(faded))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .min_size(Vec2::new((max_w - 86.0).max(110.0), 22.0)),
    );
    if toggle_resp
        .on_hover_text(crate::i18n::translate_ui("Click to view preflight remediation hints"))
        .clicked()
    {
        *expanded = !*expanded;
    }
    s_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let hide_btn = egui::Button::new(RichText::new(crate::i18n::translate_ui("x")).size(11.0).color(faded))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .min_size(Vec2::new(18.0, 20.0));
        if ui.add(hide_btn).on_hover_text(crate::i18n::translate_ui("Dismiss preflight notice")).clicked() {
            *expanded = false;
            *dismissed = true;
        }
        let chev_lbl = if *expanded { "^" } else { "v" };
        let chev_btn = egui::Button::new(RichText::new(chev_lbl).size(11.0).color(faded))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .min_size(Vec2::new(18.0, 20.0));
        if ui.add(chev_btn).clicked() {
            *expanded = !*expanded;
        }
    });

    if *expanded {
        let drop_w = (full.width() - 40.0).clamp(300.0, 450.0);
        let drop_h = (52.0 + (count as f32) * 66.0).clamp(118.0, 290.0);
        let drop_rect = Rect::from_min_size(
            Pos2::new(full.right() - 20.0 - drop_w, strip_rect.bottom() + 6.0),
            Vec2::new(drop_w, drop_h),
        );
        let drop_bg = if pal.dark {
            Color32::from_rgba_unmultiplied(18, 12, 34, 236)
        } else {
            Color32::from_rgba_unmultiplied(252, 246, 244, 242)
        };
        ui.painter().rect(
            drop_rect,
            CornerRadius::same(8),
            drop_bg,
            Stroke::new(1.0_f32, stroke_col),
            egui::StrokeKind::Inside,
        );
        let mut d_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(drop_rect.shrink2(Vec2::new(12.0, 10.0)))
                .layout(Layout::top_down(Align::LEFT)),
        );
        d_ui.horizontal(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Client Preflight Checks")).size(12.5).strong().color(pal.peach));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("Close").clicked() {
                    *expanded = false;
                }
            });
        });
        d_ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .id_salt("home_preflight_scroll")
            .max_height(drop_h - 44.0)
            .auto_shrink([false, false])
            .show(&mut d_ui, |ui| {
                for w in warnings {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("[{}]", w.code.as_str()))
                                .size(10.5)
                                .strong()
                                .color(pal.cyan),
                        );
                        ui.label(RichText::new(&w.title).size(11.5).strong().color(pal.text));
                    });
                    ui.label(RichText::new(&w.detail).size(11.0).color(pal.text_muted));
                    ui.label(RichText::new(format!("Fix: {}", w.hint)).size(11.0).color(pal.peach));
                    if w.code == PreflightCode::NvidiaShaderHeapLow && ui.small_button("Fix Heap (2048 MiB)").clicked() {
                        actions.fix_heap = true;
                    } else if w.code == PreflightCode::CacheOnHdd && ui.small_button("Enable Pipelines On SSD").clicked() {
                        cfg.pipelines_on_ssd = true;
                        actions.save_requested = true;
                        actions.refresh_cache = true;
                        if let Some(ssd) = hw.fastest_ssd {
                            actions.toast = Some(format!("Enabled Pipelines On SSD ({ssd}:) — click Save & Apply if needed."));
                        }
                    }
                    ui.add_space(6.0);
                }
            });
    }
}

/// Paints the minimalist gear glyph inside the Quick Settings button.
fn paint_gear_icon(painter: &egui::Painter, c: Pos2, r: f32, col: Color32) {
    let ring_r = r * 0.60;
    painter.circle_stroke(c, ring_r, Stroke::new(1.5_f32, col));
    painter.circle_stroke(c, r * 0.24, Stroke::new(1.4_f32, col));
    let tooth = Stroke::new(1.7_f32, col);
    for k in 0..8 {
        let a = (k as f32) * std::f32::consts::FRAC_PI_4;
        painter.line_segment(
            [Pos2::new(c.x + a.cos() * (ring_r + 0.6), c.y + a.sin() * (ring_r + 0.6)), Pos2::new(c.x + a.cos() * (r * 0.96), c.y + a.sin() * (r * 0.96))],
            tooth,
        );
    }
}
