use egui::{Align, Color32, Frame, Layout, RichText, Ui, Vec2};

use crate::config::{
    DisplayMode, DisplayResolution, FRAME_LOCK_MAX_CAP, FRAME_LOCK_UNLIMITED, FRAME_LOCK_VSYNC,
    FrameGenChoice, HardwarePreset, LauncherConfig, UpscaleQuality, UpscalerChoice,
    GameOption, frame_lock_label,
};
use crate::descriptions::describe_setting;
use crate::gpu::{GpuVendor, HardwareInfo};
use crate::theme::{
    Palette, console_budget_pane, console_detail_pane, console_section_label, console_slider_row,
    console_dropdown_row, console_stepper_row, console_subtabs, console_toggle_row, primary_btn,
    rounded_card, save_apply_btn,
};
use crate::tour::TourAnchors;

// --- Graphics & Display Panel ---
/// Renders the console-style Graphics & Display settings with right-hand dynamic descriptions.
pub fn draw_graphics_panel(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    sub_tab: &mut usize,
    focus_key: &mut String,
    anchors: &mut TourAnchors,
    on_save_apply: &mut bool,
    toast_out: &mut Option<String>,
) {
    let (sl_ok, fsr_ok) = cfg.sdk_presence();

    rounded_card(ui, pal, |ui| {
        ui.horizontal_wrapped(|ui| {
            let sub_names = [
                "PRESETS & DISPLAY",
                "UPSCALING & FG",
                "WORLD & LIGHTING",
                "CPU & TEXTURES",
            ];
            if *sub_tab > 3 {
                *sub_tab = 0;
            }
            console_subtabs(ui, pal, &sub_names, sub_tab);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(save_apply_btn(pal)).clicked() {
                    *on_save_apply = true;
                }
                let opt_resp = ui.add(primary_btn("Auto-Optimize", pal));
                anchors.graphics_auto_opt = Some(opt_resp.rect);
                if opt_resp.clicked() {
                    *focus_key = "preset".into();
                    let msg = cfg.apply_auto_optimize(hw, sl_ok, fsr_ok);
                    *toast_out = Some(msg);
                }
            });
        });

        ui.add_space(10.0);
        let pane_h = ui.available_height().clamp(390.0, 560.0);
        let avail_w = ui.available_width();
        let left_w = (avail_w * 0.60).clamp(320.0, 480.0);
        let right_w = (avail_w - left_w - 14.0).max(220.0);

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, pane_h),
                egui::Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_min_width(left_w);
                    ui.set_max_width(left_w);
                    // Scrolls when an open Advanced dropdown makes a tab taller.
                    egui::ScrollArea::vertical()
                        .id_salt(("graphics_left", *sub_tab))
                        .max_height(pane_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| match *sub_tab {
                            0 => draw_display_tab(ui, pal, cfg, hw, focus_key),
                            1 => draw_upscaling_tab(ui, pal, cfg, hw, sl_ok, fsr_ok, focus_key),
                            2 => draw_lighting_tab(ui, pal, cfg, hw, focus_key),
                            _ => draw_cpu_textures_tab(ui, pal, cfg, focus_key),
                        });
                },
            );
            ui.add_space(14.0);
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, pane_h),
                egui::Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_min_width(right_w);
                    ui.set_max_width(right_w);
                    let doc = describe_setting(focus_key, cfg, hw, sl_ok, fsr_ok);
                    console_detail_pane(ui, pal, &doc, cfg, hw);
                    ui.add_space(6.0);
                    console_budget_pane(ui, pal, cfg, hw);
                },
            );
        });
    });
}

/// Advanced mode: the in-game options (F1 menu) that belong to `group`, in
/// a dropdown at the end of its section. Preset leaves the value to the
/// preset, default is the game's own.
fn advanced_dropdown(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    focus_key: &mut String,
    group: &str,
) {
    if !cfg.graphics_advanced {
        return;
    }
    let mut options: Vec<GameOption> = crate::config::game_options(&cfg.data_root)
        .into_iter()
        .filter(|o| o.launcher_group() == group)
        .collect();
    options.sort_by_key(|o| o.section != "picture");
    let state_id = egui::Id::new(("mivc_adv_open", group));
    let mut open = ui.ctx().data_mut(|d| d.get_temp::<bool>(state_id)).unwrap_or(false);
    let changed = options.iter().filter(|o| cfg.advanced_options.contains_key(&o.id())).count();
    let note = match (options.len(), changed) {
        (0, _) => "No list yet".to_owned(),
        (1, 0) => "1 option".to_owned(),
        (n, 0) => format!("{n} options"),
        (n, s) => format!("{s} of {n} changed"),
    };
    let fk = format!("adv_group:{group}");
    let (toggled, focused) = console_dropdown_row(ui, pal, *focus_key == fk, "Advanced", &note, &mut open);
    if focused {
        *focus_key = fk;
    }
    if toggled {
        ui.ctx().data_mut(|d| d.insert_temp(state_id, open));
    }
    if !open {
        return;
    }
    ui.indent(state_id, |ui| {
        if options.is_empty() {
            ui.label(
                RichText::new("The list appears after the game has started once with this data folder.")
                    .size(11.5)
                    .color(pal.text_muted),
            );
            return;
        }
        ui.label(
            RichText::new("Preset: the value the preset writes. default: the game's own.")
                .size(11.0)
                .color(pal.text_muted),
        );
        let mut untested_shown = false;
        for o in &options {
            if o.section != "picture" && !untested_shown {
                untested_shown = true;
                ui.add_space(4.0);
                ui.label(RichText::new("Untested (effect on PC not confirmed)").size(11.0).color(pal.peach));
            }
            advanced_option_row(ui, pal, cfg, focus_key, o);
        }
    });
}

/// One in-game option as a stepper: Preset, default, then its choices.
fn advanced_option_row(ui: &mut Ui, pal: &Palette, cfg: &mut LauncherConfig, focus_key: &mut String, o: &GameOption) {
    {
        {
            let id = o.id();
            let mut values: Vec<&str> = vec!["Preset", "default"];
            values.extend(o.choices.iter().map(String::as_str));
            let cur = cfg
                .advanced_options
                .get(&id)
                .and_then(|v| values.iter().skip(1).position(|c| c == v).map(|i| i + 1))
                .unwrap_or(0);
            let fk = format!("adv:{id}");
            let (d, f) = console_stepper_row(ui, pal, *focus_key == fk, false, &o.label, values[cur], cur, values.len());
            if f {
                *focus_key = fk.clone();
            }
            if d != 0 {
                let next = (cur as i32 + d).rem_euclid(values.len() as i32) as usize;
                if next == 0 {
                    cfg.advanced_options.remove(&id);
                } else {
                    cfg.advanced_options.insert(id.clone(), values[next].to_owned());
                }
            }
        }
    }
}

/// Renders hardware presets, SKU profile, display mode, monitor resolutions, and frame cap.
fn draw_display_tab(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    focus_key: &mut String,
) {
    console_section_label(ui, pal, "Hardware Profile & Display");

    let fam_values = ["Console", "PC"];
    let fam_idx = usize::from(cfg.pc_presets);
    let (d_fam, f_fam) = console_stepper_row(
        ui,
        pal,
        focus_key == "preset_family",
        false,
        "Preset Type",
        fam_values[fam_idx],
        fam_idx,
        fam_values.len(),
    );
    if f_fam {
        *focus_key = "preset_family".into();
    }
    if d_fam != 0 {
        cfg.pc_presets = !cfg.pc_presets;
        let first = if cfg.pc_presets { HardwarePreset::High } else { HardwarePreset::XboxSeriesX };
        cfg.apply_preset(first, hw);
    }
    let family: &[HardwarePreset] = if cfg.pc_presets { &HardwarePreset::PC } else { &HardwarePreset::CONSOLE };
    let p_idx = family.iter().position(|p| *p == cfg.preset).unwrap_or(0);
    let (d_pre, f_pre) = console_stepper_row(
        ui,
        pal,
        focus_key == "preset",
        false,
        "Graphics Preset",
        cfg.preset.label(),
        p_idx,
        family.len(),
    );
    if f_pre {
        *focus_key = "preset".into();
    }
    if d_pre != 0 {
        let next = (p_idx as i32 + d_pre).rem_euclid(family.len() as i32) as usize;
        cfg.apply_preset(family[next], hw);
    }

    let (_, f_adv) = console_toggle_row(
        ui,
        pal,
        focus_key == "graphics_advanced",
        false,
        "Advanced Mode",
        &mut cfg.graphics_advanced,
    );
    if f_adv {
        *focus_key = "graphics_advanced".into();
    }

    // AMD-only options, shown only when an AMD card is detected.
    if hw.vendor == GpuVendor::Amd {
        let (_, f_al) = console_toggle_row(
            ui,
            pal,
            focus_key == "amd_antilag2",
            false,
            "AMD Anti-Lag 2",
            &mut cfg.amd_antilag2,
        );
        if f_al {
            *focus_key = "amd_antilag2".into();
        }
        let (_, f_px) = console_toggle_row(
            ui,
            pal,
            focus_key == "amd_fsr_fg_proxy",
            false,
            "FSR FG via AMD Swap Chain",
            &mut cfg.amd_fsr_fg_proxy,
        );
        if f_px {
            *focus_key = "amd_fsr_fg_proxy".into();
        }
    }

    if cfg.preset == HardwarePreset::Custom {
        let sku_values = ["Xbox Series S", "Xbox Series X"];
        let sku_idx = usize::from(cfg.custom_console_series_x);
        let (d_sku, f_sku) = console_stepper_row(
            ui,
            pal,
            focus_key == "custom_sku",
            false,
            "Console Profile",
            sku_values[sku_idx],
            sku_idx,
            sku_values.len(),
        );
        if f_sku {
            *focus_key = "custom_sku".into();
        }
        if d_sku != 0 {
            cfg.custom_console_series_x = !cfg.custom_console_series_x;
        }
    }

    let dm_idx = if cfg.display_mode == DisplayMode::Borderless { 0 } else { 1 };
    let dm_lbl = if dm_idx == 0 { "Borderless Fullscreen" } else { "Windowed" };
    let (d_dm, f_dm) = console_stepper_row(
        ui,
        pal,
        focus_key == "display_mode",
        false,
        "Display Mode",
        dm_lbl,
        dm_idx,
        2,
    );
    if f_dm {
        *focus_key = "display_mode".into();
    }
    if d_dm != 0 {
        cfg.display_mode = if dm_idx == 0 { DisplayMode::Windowed } else { DisplayMode::Borderless };
    }

    let modes = &hw.available_resolutions;
    let r_idx = modes
        .iter()
        .position(|&(w, h)| w == cfg.resolution.width && h == cfg.resolution.height)
        .unwrap_or(0);
    let (d_res, f_res) = console_stepper_row(
        ui,
        pal,
        focus_key == "resolution",
        false,
        "Resolution",
        &cfg.resolution.label(),
        r_idx,
        modes.len().max(1),
    );
    if f_res {
        *focus_key = "resolution".into();
    }
    if d_res != 0 && !modes.is_empty() {
        let next = (r_idx as i32 + d_res).rem_euclid(modes.len() as i32) as usize;
        let (nw, nh) = modes[next];
        cfg.resolution = DisplayResolution::new(nw, nh);
        cfg.preset = HardwarePreset::Custom;
    }

    let caps: [u32; 7] = [FRAME_LOCK_VSYNC, 30, 40, 60, 120, 144, FRAME_LOCK_UNLIMITED];
    let c_idx = caps
        .iter()
        .position(|&c| c == cfg.frame_lock)
        .unwrap_or_else(|| if cfg.frame_lock > FRAME_LOCK_MAX_CAP { 6 } else { 3 });
    let cap_lbl = frame_lock_label(cfg.frame_lock);
    let (d_fps, f_fps) = console_stepper_row(
        ui,
        pal,
        focus_key == "frame_lock",
        false,
        "Frame Lock",
        &cap_lbl,
        c_idx,
        caps.len(),
    );
    if f_fps {
        *focus_key = "frame_lock".into();
    }
    if d_fps != 0 {
        let next = (c_idx as i32 + d_fps).rem_euclid(caps.len() as i32) as usize;
        cfg.frame_lock = caps[next];
        cfg.preset = HardwarePreset::Custom;
    }

    let tear_locked = cfg.frame_lock == FRAME_LOCK_VSYNC;
    let (c_tear, f_tear) = console_toggle_row(
        ui,
        pal,
        focus_key == "allow_tearing",
        tear_locked,
        "Low-Latency Immediate Present",
        &mut cfg.allow_tearing,
    );
    if f_tear {
        *focus_key = "allow_tearing".into();
    }
    if c_tear {
        cfg.preset = HardwarePreset::Custom;
    }
    advanced_dropdown(ui, pal, cfg, focus_key, "display");
}

/// Renders upscaling, quality (auto-locked under Native), sharpening, and conditional Frame Gen.
fn draw_upscaling_tab(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    sl_ok: bool,
    fsr_ok: bool,
    focus_key: &mut String,
) {
    console_section_label(ui, pal, "Upscaling & Frame Generation");

    let u_idx = UpscalerChoice::ALL.iter().position(|u| *u == cfg.upscaler).unwrap_or(0);
    let (d_u, f_u) = console_stepper_row(
        ui,
        pal,
        focus_key == "upscaler",
        false,
        "Super Resolution",
        cfg.upscaler.label(),
        u_idx,
        UpscalerChoice::ALL.len(),
    );
    if f_u {
        *focus_key = "upscaler".into();
    }
    if d_u != 0 {
        let next = (u_idx as i32 + d_u).rem_euclid(UpscalerChoice::ALL.len() as i32) as usize;
        cfg.upscaler = UpscalerChoice::ALL[next];
        cfg.preset = HardwarePreset::Custom;
    }

    let q_locked = cfg.upscaler == UpscalerChoice::Native;
    let q_idx = UpscaleQuality::ALL.iter().position(|q| *q == cfg.upscale_quality).unwrap_or(0);
    let q_lbl = if q_locked { "Locked (Native)" } else { cfg.upscale_quality.label() };
    let (d_q, f_q) = console_stepper_row(
        ui,
        pal,
        focus_key == "upscale_quality",
        q_locked,
        "Upscale Quality",
        q_lbl,
        q_idx,
        UpscaleQuality::ALL.len(),
    );
    if f_q {
        *focus_key = "upscale_quality".into();
    }
    if d_q != 0 && !q_locked {
        let next = (q_idx as i32 + d_q).rem_euclid(UpscaleQuality::ALL.len() as i32) as usize;
        cfg.upscale_quality = UpscaleQuality::ALL[next];
        cfg.preset = HardwarePreset::Custom;
    }

    // Dynamic resolution: a frame rate to hold, by the render scale.
    const DRS_TARGETS: [u32; 10] = [0, 30, 36, 40, 45, 50, 60, 72, 90, 120];
    let drs_idx = DRS_TARGETS.iter().position(|v| *v == cfg.drs_target_fps).unwrap_or(0);
    let drs_lbl = if q_locked {
        "Locked (Native)".to_owned()
    } else if cfg.drs_target_fps == 0 {
        "Off".to_owned()
    } else {
        format!("Hold {} fps", cfg.drs_target_fps)
    };
    let (d_drs, f_drs) = console_stepper_row(
        ui,
        pal,
        focus_key == "drs_target_fps",
        q_locked,
        "Dynamic Resolution",
        &drs_lbl,
        drs_idx,
        DRS_TARGETS.len(),
    );
    if f_drs {
        *focus_key = "drs_target_fps".into();
    }
    if d_drs != 0 && !q_locked {
        let next = (drs_idx as i32 + d_drs).rem_euclid(DRS_TARGETS.len() as i32) as usize;
        cfg.drs_target_fps = DRS_TARGETS[next];
        cfg.preset = HardwarePreset::Custom;
    }
    if cfg.drs_target_fps > 0 && !q_locked {
        let min_disp = format!("{:.0}%", cfg.drs_min_scale * 100.0);
        let (c_min, f_min) = console_slider_row(
            ui,
            pal,
            focus_key == "drs_min_scale",
            false,
            "Lowest Render Scale",
            &mut cfg.drs_min_scale,
            0.33..=1.0,
            &min_disp,
        );
        if f_min {
            *focus_key = "drs_min_scale".into();
        }
        if c_min {
            cfg.preset = HardwarePreset::Custom;
        }
    }

    let sharp_disp = format!("{:.2}", cfg.sharpening);
    let (c_sharp, f_sharp) = console_slider_row(
        ui,
        pal,
        focus_key == "sharpening",
        false,
        "Sharpening",
        &mut cfg.sharpening,
        0.0..=1.0,
        &sharp_disp,
    );
    if f_sharp {
        *focus_key = "sharpening".into();
    }
    if c_sharp {
        cfg.preset = HardwarePreset::Custom;
    }

    // DLSS render preset: Auto gives each mode NVIDIA's own (K up to
    // Balanced, M at Performance, L at Ultra Performance).
    const DLSS_PRESETS: [(&str, &str); 6] = [
        ("auto", "Auto (per quality mode)"),
        ("K", "K (sharpest, DLAA to Balanced)"),
        ("M", "M (Performance)"),
        ("L", "L (Ultra Performance)"),
        ("J", "J"),
        ("E", "E (older, softer)"),
    ];
    let dp_locked = matches!(cfg.upscaler, UpscalerChoice::Native | UpscalerChoice::AmdFsr | UpscalerChoice::IntelXess);
    let dp_idx = DLSS_PRESETS
        .iter()
        .position(|(k, _)| k.eq_ignore_ascii_case(cfg.dlss_preset.trim()))
        .unwrap_or(0);
    let dp_lbl = if dp_locked { "DLSS only" } else { DLSS_PRESETS[dp_idx].1 };
    let (d_dp, f_dp) = console_stepper_row(
        ui,
        pal,
        focus_key == "dlss_preset",
        dp_locked,
        "DLSS Preset",
        dp_lbl,
        dp_idx,
        DLSS_PRESETS.len(),
    );
    if f_dp {
        *focus_key = "dlss_preset".into();
    }
    if d_dp != 0 && !dp_locked {
        let next = (dp_idx as i32 + d_dp).rem_euclid(DLSS_PRESETS.len() as i32) as usize;
        cfg.dlss_preset = DLSS_PRESETS[next].0.to_owned();
        cfg.preset = HardwarePreset::Custom;
    }

    let fg_resolved = cfg.resolve_frame_gen(hw, sl_ok, fsr_ok);
    let vsync_locks = cfg.frame_lock == FRAME_LOCK_VSYNC;
    let fg_idx = FrameGenChoice::ALL.iter().position(|f| *f == cfg.frame_gen).unwrap_or(0);
    let fg_lbl = if cfg.frame_gen == FrameGenChoice::Auto && fg_resolved.active {
        format!("Auto -> {} ({}x)", fg_resolved.engine_name, fg_resolved.effective_mult)
    } else {
        cfg.frame_gen.label().to_owned()
    };
    let (d_fg, f_fg) = console_stepper_row(
        ui,
        pal,
        focus_key == "frame_gen",
        vsync_locks,
        "Frame Generation",
        &fg_lbl,
        fg_idx,
        FrameGenChoice::ALL.len(),
    );
    if f_fg {
        *focus_key = "frame_gen".into();
    }
    if d_fg != 0 && !vsync_locks {
        let next = (fg_idx as i32 + d_fg).rem_euclid(FrameGenChoice::ALL.len() as i32) as usize;
        cfg.frame_gen = FrameGenChoice::ALL[next];
        cfg.preset = HardwarePreset::Custom;
    }

    if cfg.frame_gen != FrameGenChoice::Off && fg_resolved.active {
        let mults = [2u32, 3, 4, 8];
        let allowed_mults: Vec<u32> = mults.into_iter().filter(|m| *m <= fg_resolved.max_mult).collect();
        let m_idx = allowed_mults.iter().position(|m| *m == fg_resolved.effective_mult).unwrap_or(0);
        let (d_m, f_m) = console_stepper_row(
            ui,
            pal,
            focus_key == "fg_mult",
            false,
            "FG Multiplier",
            &format!("{}x ({})", fg_resolved.effective_mult, fg_resolved.engine_name),
            m_idx,
            allowed_mults.len().max(1),
        );
        if f_m {
            *focus_key = "fg_mult".into();
        }
        if d_m != 0 && !allowed_mults.is_empty() {
            let next = (m_idx as i32 + d_m).rem_euclid(allowed_mults.len() as i32) as usize;
            cfg.frame_gen_multiplier = allowed_mults[next];
            cfg.preset = HardwarePreset::Custom;
        }
    }

    if let Some(ref warn_msg) = fg_resolved.conflict_warning {
        ui.add_space(6.0);
        let yellow = Color32::from_rgb(255, 212, 72);
        Frame::new()
            .fill(yellow.gamma_multiply(0.12))
            .corner_radius(egui::CornerRadius::same(5))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.label(RichText::new(warn_msg).size(11.5).strong().color(yellow));
            });
    }

    if hw.is_rtx_20_30() {
        let (_, f_sm) = console_toggle_row(
            ui,
            pal,
            focus_key == "dlssg_sm86",
            false,
            "RTX 20/30 Frame Generation (dlssg_sm86)",
            &mut cfg.dlssg_sm86_enabled,
        );
        if f_sm {
            *focus_key = "dlssg_sm86".into();
        }
        const SR_MODES: [(&str, &str); 3] = [("off", "Off"), ("perf", "Performance"), ("precision", "Precision")];
        let sr_idx = SR_MODES.iter().position(|(k, _)| *k == cfg.dlssg_sm86_sr.as_str()).unwrap_or(0);
        let (d_sr, f_sr) = console_stepper_row(
            ui,
            pal,
            focus_key == "dlssg_sm86_sr",
            !cfg.dlssg_sm86_enabled,
            "RTX 20/30 DLSS Upscaler Speed-Up",
            SR_MODES[sr_idx].1,
            sr_idx,
            SR_MODES.len(),
        );
        if f_sr {
            *focus_key = "dlssg_sm86_sr".into();
        }
        if d_sr != 0 && cfg.dlssg_sm86_enabled {
            let next = (sr_idx as i32 + d_sr).rem_euclid(SR_MODES.len() as i32) as usize;
            cfg.dlssg_sm86_sr = SR_MODES[next].0.to_owned();
            cfg.preset = HardwarePreset::Custom;
        }
    }

    let (c_hud, f_hud) = console_toggle_row(
        ui,
        pal,
        focus_key == "hudless_fg",
        false,
        "HUD-less Frame Preservation",
        &mut cfg.hudless_fg,
    );
    if f_hud {
        *focus_key = "hudless_fg".into();
    }
    if c_hud {
        cfg.preset = HardwarePreset::Custom;
    }

    let reflex_vals = ["off", "on", "boost"];
    let r_idx = reflex_vals.iter().position(|v| *v == cfg.reflex_mode.as_str()).unwrap_or(1);
    let r_lbl = match r_idx {
        0 => "Off",
        1 => "On",
        _ => "On + Boost",
    };
    let (d_ref, f_ref) = console_stepper_row(
        ui,
        pal,
        focus_key == "reflex",
        false,
        "NVIDIA Reflex",
        r_lbl,
        r_idx,
        3,
    );
    if f_ref {
        *focus_key = "reflex".into();
    }
    if d_ref != 0 {
        let next = (r_idx as i32 + d_ref).rem_euclid(3) as usize;
        cfg.reflex_mode = reflex_vals[next].to_owned();
        cfg.preset = HardwarePreset::Custom;
    }
    advanced_dropdown(ui, pal, cfg, focus_key, "upscaling");
}

/// Renders world lighting, shadow cascades, reflections, water quality, and RT switches.
fn draw_lighting_tab(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    focus_key: &mut String,
) {
    console_section_label(ui, pal, "Lighting, Shadows & Reflections");
    let tiers = ["Low", "Medium", "High", "Ultra"];

    let sh_idx = (cfg.shadow_quality as usize).min(3);
    let (d_sh, f_sh) = console_stepper_row(
        ui,
        pal,
        focus_key == "shadow_quality",
        false,
        "Shadow Quality",
        tiers[sh_idx],
        sh_idx,
        4,
    );
    if f_sh {
        *focus_key = "shadow_quality".into();
    }
    if d_sh != 0 {
        cfg.shadow_quality = (sh_idx as i32 + d_sh).rem_euclid(4) as u8;
        cfg.preset = HardwarePreset::Custom;
    }

    let rf_idx = (cfg.reflection_quality as usize).min(3);
    let (d_rf, f_rf) = console_stepper_row(
        ui,
        pal,
        focus_key == "reflection_quality",
        false,
        "Reflection Quality",
        tiers[rf_idx],
        rf_idx,
        4,
    );
    if f_rf {
        *focus_key = "reflection_quality".into();
    }
    if d_rf != 0 {
        cfg.reflection_quality = (rf_idx as i32 + d_rf).rem_euclid(4) as u8;
        cfg.preset = HardwarePreset::Custom;
    }

    let w_idx = if cfg.water_quality > 0 { 1 } else { 0 };
    let (d_w, f_w) = console_stepper_row(
        ui,
        pal,
        focus_key == "water_quality",
        false,
        "Water Reflections",
        if w_idx == 1 { "High (SSR)" } else { "Normal" },
        w_idx,
        2,
    );
    if f_w {
        *focus_key = "water_quality".into();
    }
    if d_w != 0 {
        cfg.water_quality = if w_idx == 0 { 1 } else { 0 };
        cfg.preset = HardwarePreset::Custom;
    }

    let rt_locked = !hw.dxr_supported || hw.is_8gb_tier();
    let (c_rt, f_rt) = console_toggle_row(
        ui,
        pal,
        focus_key == "ray_tracing",
        rt_locked,
        "Ray-Traced Lighting (DXR)",
        &mut cfg.ray_tracing,
    );
    if f_rt {
        *focus_key = "ray_tracing".into();
    }
    if c_rt {
        cfg.preset = HardwarePreset::Custom;
    }
    ui.label(RichText::new("Not fully optimized yet; may cause visual artifacts.").size(11.0).color(pal.peach));

    let (c_sr, f_sr) = console_toggle_row(
        ui,
        pal,
        focus_key == "shader_replace",
        false,
        "Enhanced Surface Shaders",
        &mut cfg.shader_replace_enabled,
    );
    if f_sr {
        *focus_key = "shader_replace".into();
    }
    if c_sr {
        cfg.preset = HardwarePreset::Custom;
    }

    let (c_al, f_al) = console_toggle_row(
        ui,
        pal,
        focus_key == "ambient_light",
        false,
        "Ambient Indirect Light",
        &mut cfg.ambient_light,
    );
    if f_al {
        *focus_key = "ambient_light".into();
    }
    if c_al {
        cfg.preset = HardwarePreset::Custom;
    }

    let (c_as, f_as) = console_toggle_row(
        ui,
        pal,
        focus_key == "ambient_specular",
        false,
        "Surface Specular Polish",
        &mut cfg.ambient_specular,
    );
    if f_as {
        *focus_key = "ambient_specular".into();
    }
    if c_as {
        cfg.preset = HardwarePreset::Custom;
    }

    let (c_mb, f_mb) = console_toggle_row(
        ui,
        pal,
        focus_key == "motion_blur",
        false,
        "Motion Blur",
        &mut cfg.motion_blur,
    );
    if f_mb {
        *focus_key = "motion_blur".into();
    }
    if c_mb {
        cfg.preset = HardwarePreset::Custom;
    }
    advanced_dropdown(ui, pal, cfg, focus_key, "lighting");
}

/// Renders CPU-bound population/traffic sliders, LODs, culling, texture detail, and filtering.
fn draw_cpu_textures_tab(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    focus_key: &mut String,
) {
    console_section_label(ui, pal, "World & CPU-Bound Settings");

    let pop_str = format!("{:.2}x", cfg.population_density);
    let (c_pop, f_pop) = console_slider_row(
        ui,
        pal,
        focus_key == "population_density",
        false,
        "Population Density",
        &mut cfg.population_density,
        0.25..=1.25,
        &pop_str,
    );
    if f_pop {
        *focus_key = "population_density".into();
    }
    if c_pop {
        cfg.preset = HardwarePreset::Custom;
    }

    let veh_str = format!("{:.2}x", cfg.vehicle_density);
    let (c_veh, f_veh) = console_slider_row(
        ui,
        pal,
        focus_key == "vehicle_density",
        false,
        "Vehicle Density",
        &mut cfg.vehicle_density,
        0.25..=1.25,
        &veh_str,
    );
    if f_veh {
        *focus_key = "vehicle_density".into();
    }
    if c_veh {
        cfg.preset = HardwarePreset::Custom;
    }

    let draw_str = format!("{:.2}x", cfg.draw_scale);
    let (c_draw, f_draw) = console_slider_row(
        ui,
        pal,
        focus_key == "draw_scale",
        false,
        "World Draw Scale",
        &mut cfg.draw_scale,
        0.20..=1.50,
        &draw_str,
    );
    if f_draw {
        *focus_key = "draw_scale".into();
    }
    if c_draw {
        cfg.preset = HardwarePreset::Custom;
    }

    let crowd_str = format!("{:.2}x", cfg.crowd_density);
    let (c_crowd, f_crowd) = console_slider_row(
        ui,
        pal,
        focus_key == "crowd_density",
        false,
        "Crowd Density",
        &mut cfg.crowd_density,
        0.0..=1.50,
        &crowd_str,
    );
    if f_crowd {
        *focus_key = "crowd_density".into();
    }
    if c_crowd {
        cfg.preset = HardwarePreset::Custom;
    }

    let traffic_str = format!("{:.2}x", cfg.traffic_density);
    let (c_traffic, f_traffic) = console_slider_row(
        ui,
        pal,
        focus_key == "traffic_density",
        false,
        "Traffic Density",
        &mut cfg.traffic_density,
        0.0..=1.50,
        &traffic_str,
    );
    if f_traffic {
        *focus_key = "traffic_density".into();
    }
    if c_traffic {
        cfg.preset = HardwarePreset::Custom;
    }

    let lod_str = format!("{:.2}x", cfg.lod_scale);
    let (c_lod, f_lod) = console_slider_row(
        ui,
        pal,
        focus_key == "lod_scale",
        false,
        "World LOD Scale",
        &mut cfg.lod_scale,
        0.25..=1.20,
        &lod_str,
    );
    if f_lod {
        *focus_key = "lod_scale".into();
    }
    if c_lod {
        cfg.preset = HardwarePreset::Custom;
    }

    let grs_str = format!("{:.2}", cfg.grass_lod);
    let (c_grs, f_grs) = console_slider_row(
        ui,
        pal,
        focus_key == "grass_lod",
        false,
        "Grass Density",
        &mut cfg.grass_lod,
        0.0..=1.0,
        &grs_str,
    );
    if f_grs {
        *focus_key = "grass_lod".into();
    }
    if c_grs {
        cfg.preset = HardwarePreset::Custom;
    }

    let cull_str = format!("{:.2}", cfg.small_cull_threshold);
    let (c_cull, f_cull) = console_slider_row(
        ui,
        pal,
        focus_key == "small_cull",
        false,
        "Small Object Culling",
        &mut cfg.small_cull_threshold,
        0.5..=5.0,
        &cull_str,
    );
    if f_cull {
        *focus_key = "small_cull".into();
    }
    if c_cull {
        cfg.preset = HardwarePreset::Custom;
    }

    let (c_cpu, f_cpu) = console_toggle_row(
        ui,
        pal,
        focus_key == "cpu_draw_boost",
        false,
        "CPU Draw-Call Reduction",
        &mut cfg.cpu_draw_boost,
    );
    if f_cpu {
        *focus_key = "cpu_draw_boost".into();
    }
    if c_cpu {
        cfg.preset = HardwarePreset::Custom;
    }

    advanced_dropdown(ui, pal, cfg, focus_key, "world");

    console_section_label(ui, pal, "Textures & Sampling");
    let tex_dims = [(0u32, "Native"), (4096, "Ultra 4K"), (2048, "High 2K"), (1024, "Med 1K")];
    let t_idx = tex_dims.iter().position(|(d, _)| *d == cfg.texture_max_dim).unwrap_or(0);
    let (d_tex, f_tex) = console_stepper_row(
        ui,
        pal,
        focus_key == "texture_max_dim",
        false,
        "Texture Detail",
        tex_dims[t_idx].1,
        t_idx,
        tex_dims.len(),
    );
    if f_tex {
        *focus_key = "texture_max_dim".into();
    }
    if d_tex != 0 {
        let next = (t_idx as i32 + d_tex).rem_euclid(tex_dims.len() as i32) as usize;
        cfg.texture_max_dim = tex_dims[next].0;
        cfg.preset = HardwarePreset::Custom;
    }

    let af_vals = [1u32, 4, 8, 16];
    let af_idx = af_vals.iter().position(|a| *a == cfg.anisotropic).unwrap_or(3);
    let af_lbl = if af_vals[af_idx] == 1 { "Off".into() } else { format!("{}x", af_vals[af_idx]) };
    let (d_af, f_af) = console_stepper_row(
        ui,
        pal,
        focus_key == "anisotropic",
        false,
        "Anisotropic Filtering",
        &af_lbl,
        af_idx,
        af_vals.len(),
    );
    if f_af {
        *focus_key = "anisotropic".into();
    }
    if d_af != 0 {
        let next = (af_idx as i32 + d_af).rem_euclid(af_vals.len() as i32) as usize;
        cfg.anisotropic = af_vals[next];
        cfg.preset = HardwarePreset::Custom;
    }

    let mip_vals: [(f32, &str); 7] = [
        (-2.0, "-2.0 (Ultra Sharp)"),
        (-1.5, "Native (-1.5)"),
        (-1.0, "-1.0 (Sharp)"),
        (-0.5, "-0.5 (Soft)"),
        (0.0, "0.0 (Softer)"),
        (0.5, "+0.5 (Blurry)"),
        (1.0, "+1.0 (Lowest)"),
    ];
    let mip_idx = mip_vals
        .iter()
        .enumerate()
        .min_by(|(_, (a, _)), (_, (b, _))| (a - cfg.mip_lod_bias).abs().total_cmp(&(b - cfg.mip_lod_bias).abs()))
        .map_or(1, |(i, _)| i);
    let (d_bias, f_bias) = console_stepper_row(
        ui,
        pal,
        focus_key == "mip_lod_bias",
        false,
        "Texture Mip LOD Bias",
        mip_vals[mip_idx].1,
        mip_idx,
        mip_vals.len(),
    );
    if f_bias {
        *focus_key = "mip_lod_bias".into();
    }
    if d_bias != 0 {
        let next = (mip_idx as i32 + d_bias).rem_euclid(mip_vals.len() as i32) as usize;
        cfg.mip_lod_bias = mip_vals[next].0;
        cfg.preset = HardwarePreset::Custom;
    }

    let (c_ed, f_ed) = console_toggle_row(
        ui,
        pal,
        focus_key == "early_depth",
        false,
        "Early Depth-Stencil",
        &mut cfg.early_depth,
    );
    if f_ed {
        *focus_key = "early_depth".into();
    }
    if c_ed {
        cfg.preset = HardwarePreset::Custom;
    }
    advanced_dropdown(ui, pal, cfg, focus_key, "textures");
}
