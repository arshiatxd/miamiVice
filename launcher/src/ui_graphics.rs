use egui::{Align, Color32, Frame, RichText, Ui, Vec2};

use crate::config::{
    DisplayMode, DisplayResolution, FRAME_LOCK_MAX_CAP, FRAME_LOCK_UNLIMITED, FRAME_LOCK_VSYNC,
    FrameGenChoice, GameOption, HardwarePreset, LauncherConfig, TriState, UpscaleQuality,
    UpscalerChoice, frame_lock_label,
};
use crate::descriptions::describe_setting;
use crate::gpu::{GpuVendor, HardwareInfo};
use crate::theme::{
    Palette, console_budget_pane, console_detail_pane, console_dropdown_row, console_section_label,
    console_segmented_row, console_select_row, console_slider_row_ex, console_subtabs_with_actions,
    console_toggle_row, console_toggle_row_ex, primary_btn, rounded_card, save_apply_btn,
    soft_btn,
};
use crate::tour::TourAnchors;

// --- Graphics & Display Panel ---
/// Renders the console-style Graphics & Display settings with right-hand dynamic descriptions.
fn has_graphics_changes(cfg: &LauncherConfig, saved: &LauncherConfig) -> bool {
    cfg.pc_presets != saved.pc_presets
        || cfg.preset != saved.preset
        || cfg.custom_console_series_x != saved.custom_console_series_x
        || cfg.display_mode != saved.display_mode
        || cfg.resolution != saved.resolution
        || cfg.frame_lock != saved.frame_lock
        || cfg.allow_tearing != saved.allow_tearing
        || cfg.upscaler != saved.upscaler
        || cfg.upscale_quality != saved.upscale_quality
        || (cfg.sharpening - saved.sharpening).abs() > 0.001
        || cfg.dlss_preset != saved.dlss_preset
        || cfg.frame_gen != saved.frame_gen
        || cfg.frame_gen_multiplier != saved.frame_gen_multiplier
        || cfg.hudless_fg != saved.hudless_fg
        || cfg.reflex_mode != saved.reflex_mode
        || cfg.dlss_ray_reconstruction != saved.dlss_ray_reconstruction
        || cfg.dlss_neural_rendering != saved.dlss_neural_rendering
        || cfg.dlss_neural_rendering_scale != saved.dlss_neural_rendering_scale
        || cfg.dlss_neural_rendering_intensity != saved.dlss_neural_rendering_intensity
        || cfg.reflex_frame_warp != saved.reflex_frame_warp
        || cfg.frame_warp_reach != saved.frame_warp_reach
        || cfg.amd_antilag2 != saved.amd_antilag2
        || cfg.amd_fsr_fg_proxy != saved.amd_fsr_fg_proxy
        || cfg.amd_fsr_version != saved.amd_fsr_version
        || cfg.amd_fsr_fg_version != saved.amd_fsr_fg_version
        || cfg.amd_fsr_auto_exposure != saved.amd_fsr_auto_exposure
        || cfg.shadow_quality != saved.shadow_quality
        || cfg.reflection_quality != saved.reflection_quality
        || cfg.water_quality != saved.water_quality
        || cfg.ray_tracing != saved.ray_tracing
        || cfg.shader_replace_enabled != saved.shader_replace_enabled
        || cfg.motion_blur != saved.motion_blur
        || cfg.postfx_depth_of_field != saved.postfx_depth_of_field
        || cfg.postfx_aim_vignette != saved.postfx_aim_vignette
        || cfg.texture_max_dim != saved.texture_max_dim
        || cfg.anisotropic != saved.anisotropic
        || (cfg.mip_lod_bias - saved.mip_lod_bias).abs() > 0.001
        || cfg.cpu_draw_boost != saved.cpu_draw_boost
        || (cfg.lod_scale - saved.lod_scale).abs() > 0.001
        || (cfg.draw_scale - saved.draw_scale).abs() > 0.001
        || cfg.advanced_options != saved.advanced_options
}

pub fn draw_graphics_panel(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    saved_cfg: &LauncherConfig,
    hw: &HardwareInfo,
    sub_tab: &mut usize,
    focus_key: &mut String,
    anchors: &mut TourAnchors,
    on_save_apply: &mut bool,
    on_revert: &mut bool,
    toast_out: &mut Option<String>,
) {
    let (sl_ok, fsr_ok) = cfg.sdk_presence();
    let dirty_any = has_graphics_changes(cfg, saved_cfg);

    rounded_card(ui, pal, |ui| {
        let sub_names = [
            "PRESETS & DISPLAY",
            "UPSCALING & FG",
            "WORLD & LIGHTING",
            "CPU & TEXTURES",
        ];
        if *sub_tab > 3 {
            *sub_tab = 0;
        }
        let actions_w = if dirty_any { 340.0 } else { 244.0 };
        console_subtabs_with_actions(ui, pal, &sub_names, sub_tab, actions_w, |ui| {
            if ui.add(save_apply_btn(pal)).clicked() {
                *on_save_apply = true;
            }
            if dirty_any
                && ui
                    .add(soft_btn("↺ Revert", pal))
                    .on_hover_text(crate::i18n::translate_ui("Discard unsaved Graphics & Display changes and restore saved values."))
                    .clicked()
            {
                *on_revert = true;
            }
            let opt_resp = ui.add(primary_btn("Auto-Optimize", pal));
            anchors.graphics_auto_opt = Some(opt_resp.rect);
            if opt_resp.clicked() {
                *focus_key = "preset".into();
                let msg = cfg.apply_auto_optimize(hw, sl_ok, fsr_ok);
                *toast_out = Some(msg);
            }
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
                    let mut left_scroll = egui::ScrollArea::vertical()
                        .id_salt(("graphics_left", *sub_tab))
                        .max_height(pane_h)
                        .auto_shrink([false, true]);
                    if *sub_tab == 2
                        && std::env::var("MIVC_PREVIEW_STATE").as_deref() == Ok("graphics_lighting")
                    {
                        left_scroll = left_scroll.vertical_scroll_offset(320.0);
                    }
                    left_scroll.show(ui, |ui| match *sub_tab {
                            0 => draw_display_tab(ui, pal, cfg, saved_cfg, hw, focus_key),
                            1 => draw_upscaling_tab(ui, pal, cfg, saved_cfg, hw, sl_ok, fsr_ok, focus_key),
                            2 => draw_lighting_tab(ui, pal, cfg, saved_cfg, hw, focus_key),
                            _ => draw_cpu_textures_tab(ui, pal, cfg, saved_cfg, focus_key),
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
                    egui::ScrollArea::vertical()
                        .id_salt(("graphics_right", *sub_tab))
                        .max_height(pane_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let doc = describe_setting(focus_key, cfg, hw, sl_ok, fsr_ok);
                            console_detail_pane(ui, pal, &doc, cfg, hw);
                            ui.add_space(6.0);
                            console_budget_pane(ui, pal, cfg, hw);
                        });
                },
            );
        });
    });
}

/// Advanced mode: F1 in-game options for `group`, applied after the preset.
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
                RichText::new(crate::i18n::translate_ui("The list appears after the game has started once with this data folder."))
                    .size(11.5)
                    .color(pal.text_muted),
            );
            return;
        }
        ui.label(
            RichText::new(crate::i18n::translate_ui("Preset: the value the preset writes. default: the game's own."))
                .size(11.0)
                .color(pal.text_muted),
        );
        let mut untested_shown = false;
        for o in &options {
            if o.section != "picture" && !untested_shown {
                untested_shown = true;
                ui.add_space(4.0);
                ui.label(RichText::new(crate::i18n::translate_ui("Untested (effect on PC not confirmed)")).size(11.0).color(pal.peach));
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
            let mut cur_idx = cur;
            let changed = if values.len() <= 4 {
                let (c, f, _) = console_segmented_row(ui, pal, *focus_key == fk, false, &o.label, &values, &mut cur_idx, false);
                if f {
                    *focus_key = fk.clone();
                }
                c
            } else {
                let (c, f, _) = console_select_row(ui, pal, *focus_key == fk, false, &fk, &o.label, &values, &mut cur_idx, false);
                if f {
                    *focus_key = fk.clone();
                }
                c
            };
            if changed {
                if cur_idx == 0 {
                    cfg.advanced_options.remove(&id);
                } else {
                    cfg.advanced_options.insert(id.clone(), values[cur_idx].to_owned());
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
    saved_cfg: &LauncherConfig,
    hw: &HardwareInfo,
    focus_key: &mut String,
) {
    console_section_label(ui, pal, "Hardware Profile & Display");

    let fam_values = ["Console", "PC"];
    let mut fam_idx = usize::from(cfg.pc_presets);
    let (fam_chg, f_fam, fam_rev) = console_segmented_row(
        ui,
        pal,
        focus_key == "preset_family",
        false,
        "Preset Type",
        &fam_values,
        &mut fam_idx,
        cfg.pc_presets != saved_cfg.pc_presets,
    );
    if f_fam {
        *focus_key = "preset_family".into();
    }
    if fam_rev {
        cfg.pc_presets = saved_cfg.pc_presets;
    } else if fam_chg {
        cfg.pc_presets = fam_idx == 1;
        let first = if cfg.pc_presets { HardwarePreset::High } else { HardwarePreset::XboxSeriesX };
        cfg.apply_preset(first, hw);
    }

    let family: &[HardwarePreset] = if cfg.pc_presets { &HardwarePreset::PC } else { &HardwarePreset::CONSOLE };
    let pre_labels: Vec<&str> = family.iter().map(|p| p.short_label()).collect();
    let mut p_idx = family.iter().position(|p| *p == cfg.preset).unwrap_or(0);
    let (p_chg, f_pre, p_rev) = if family.len() <= 4 {
        console_segmented_row(
            ui,
            pal,
            focus_key == "preset",
            false,
            "Graphics Preset",
            &pre_labels,
            &mut p_idx,
            cfg.preset != saved_cfg.preset,
        )
    } else {
        console_select_row(
            ui,
            pal,
            focus_key == "preset",
            false,
            "preset",
            "Graphics Preset",
            &pre_labels,
            &mut p_idx,
            cfg.preset != saved_cfg.preset,
        )
    };
    if f_pre {
        *focus_key = "preset".into();
    }
    if p_rev {
        cfg.apply_preset(saved_cfg.preset, hw);
    } else if p_chg {
        cfg.apply_preset(family[p_idx], hw);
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
        let gen_label = hw
            .amd_generation_label()
            .map(|g| format!("AMD Radeon · {g}"))
            .unwrap_or_else(|| "AMD Radeon".to_owned());
        console_section_label(ui, pal, &gen_label);
        let mod_al = cfg.amd_antilag2 != saved_cfg.amd_antilag2;
        let (_, f_al, al_rev) = console_toggle_row_ex(
            ui,
            pal,
            focus_key == "amd_antilag2",
            false,
            "AMD Anti-Lag 2",
            &mut cfg.amd_antilag2,
            mod_al,
        );
        if f_al {
            *focus_key = "amd_antilag2".into();
        }
        if al_rev {
            cfg.amd_antilag2 = saved_cfg.amd_antilag2;
        }
        let mod_px = cfg.amd_fsr_fg_proxy != saved_cfg.amd_fsr_fg_proxy;
        let (_, f_px, px_rev) = console_toggle_row_ex(
            ui,
            pal,
            focus_key == "amd_fsr_fg_proxy",
            false,
            "FSR FG via AMD Swap Chain",
            &mut cfg.amd_fsr_fg_proxy,
            mod_px,
        );
        if f_px {
            *focus_key = "amd_fsr_fg_proxy".into();
        }
        if px_rev {
            cfg.amd_fsr_fg_proxy = saved_cfg.amd_fsr_fg_proxy;
        }
        let fsr_vers = ["auto", "3.1", "4.0"];
        let fsr_labels = ["Auto", "FSR 3.1", "FSR 4.0"];
        let mut fv_idx = fsr_vers
            .iter()
            .position(|v| cfg.amd_fsr_version.eq_ignore_ascii_case(v))
            .unwrap_or(0);
        let (fv_chg, f_fv, fv_rev) = console_segmented_row(
            ui,
            pal,
            focus_key == "amd_fsr_version",
            false,
            "FSR Upscaler Version",
            &fsr_labels,
            &mut fv_idx,
            cfg.amd_fsr_version != saved_cfg.amd_fsr_version,
        );
        if f_fv {
            *focus_key = "amd_fsr_version".into();
        }
        if fv_rev {
            cfg.amd_fsr_version = saved_cfg.amd_fsr_version.clone();
        } else if fv_chg {
            cfg.amd_fsr_version = fsr_vers[fv_idx].to_owned();
        }
        let mut ffg_idx = fsr_vers
            .iter()
            .position(|v| cfg.amd_fsr_fg_version.eq_ignore_ascii_case(v))
            .unwrap_or(0);
        let (ffg_chg, f_ffg, ffg_rev) = console_segmented_row(
            ui,
            pal,
            focus_key == "amd_fsr_fg_version",
            false,
            "FSR FG Version",
            &fsr_labels,
            &mut ffg_idx,
            cfg.amd_fsr_fg_version != saved_cfg.amd_fsr_fg_version,
        );
        if f_ffg {
            *focus_key = "amd_fsr_fg_version".into();
        }
        if ffg_rev {
            cfg.amd_fsr_fg_version = saved_cfg.amd_fsr_fg_version.clone();
        } else if ffg_chg {
            cfg.amd_fsr_fg_version = fsr_vers[ffg_idx].to_owned();
        }
        let ae_opts = [TriState::Auto, TriState::On, TriState::Off];
        let ae_labels = ["Auto", "On", "Off"];
        let mut ae_idx = ae_opts
            .iter()
            .position(|v| *v == cfg.amd_fsr_auto_exposure)
            .unwrap_or(0);
        let (ae_chg, f_ae, ae_rev) = console_segmented_row(
            ui,
            pal,
            focus_key == "amd_fsr_auto_exposure",
            false,
            "FSR Auto Exposure",
            &ae_labels,
            &mut ae_idx,
            cfg.amd_fsr_auto_exposure != saved_cfg.amd_fsr_auto_exposure,
        );
        if f_ae {
            *focus_key = "amd_fsr_auto_exposure".into();
        }
        if ae_rev {
            cfg.amd_fsr_auto_exposure = saved_cfg.amd_fsr_auto_exposure;
        } else if ae_chg {
            cfg.amd_fsr_auto_exposure = ae_opts[ae_idx];
        }
    }

    if cfg.preset == HardwarePreset::Custom {
        let sku_values = ["Series S", "Series X"];
        let mut sku_idx = usize::from(cfg.custom_console_series_x);
        let (sku_chg, f_sku, sku_rev) = console_segmented_row(
            ui,
            pal,
            focus_key == "custom_sku",
            false,
            "Console Profile",
            &sku_values,
            &mut sku_idx,
            cfg.custom_console_series_x != saved_cfg.custom_console_series_x,
        );
        if f_sku {
            *focus_key = "custom_sku".into();
        }
        if sku_rev {
            cfg.custom_console_series_x = saved_cfg.custom_console_series_x;
        } else if sku_chg {
            cfg.custom_console_series_x = sku_idx == 1;
        }
    }

    let dm_values = ["Borderless", "Windowed"];
    let mut dm_idx = if cfg.display_mode == DisplayMode::Borderless { 0 } else { 1 };
    let (dm_chg, f_dm, dm_rev) = console_segmented_row(
        ui,
        pal,
        focus_key == "display_mode",
        false,
        "Display Mode",
        &dm_values,
        &mut dm_idx,
        cfg.display_mode != saved_cfg.display_mode,
    );
    if f_dm {
        *focus_key = "display_mode".into();
    }
    if dm_rev {
        cfg.display_mode = saved_cfg.display_mode;
    } else if dm_chg {
        cfg.display_mode = if dm_idx == 0 { DisplayMode::Borderless } else { DisplayMode::Windowed };
    }

    let modes = &hw.available_resolutions;
    let res_strings: Vec<String> = modes.iter().map(|&(w, h)| DisplayResolution::new(w, h).label()).collect();
    let res_refs: Vec<&str> = res_strings.iter().map(String::as_str).collect();
    let mut r_idx = modes
        .iter()
        .position(|&(w, h)| w == cfg.resolution.width && h == cfg.resolution.height)
        .unwrap_or(0);
    let (r_chg, f_res, r_rev) = console_select_row(
        ui,
        pal,
        focus_key == "resolution",
        false,
        "resolution",
        "Resolution",
        &res_refs,
        &mut r_idx,
        cfg.resolution != saved_cfg.resolution,
    );
    if f_res {
        *focus_key = "resolution".into();
    }
    if r_rev {
        cfg.resolution = saved_cfg.resolution;
    } else if r_chg && !modes.is_empty() {
        let (nw, nh) = modes[r_idx];
        cfg.resolution = DisplayResolution::new(nw, nh);
        cfg.preset = HardwarePreset::Custom;
    }

    let caps: [u32; 7] = [FRAME_LOCK_VSYNC, 30, 40, 60, 120, 144, FRAME_LOCK_UNLIMITED];
    let cap_strings: Vec<String> = caps.iter().map(|&c| frame_lock_label(c)).collect();
    let cap_refs: Vec<&str> = cap_strings.iter().map(String::as_str).collect();
    let mut c_idx = caps
        .iter()
        .position(|&c| c == cfg.frame_lock)
        .unwrap_or_else(|| if cfg.frame_lock > FRAME_LOCK_MAX_CAP { 6 } else { 3 });
    let (fps_chg, f_fps, fps_rev) = console_select_row(
        ui,
        pal,
        focus_key == "frame_lock",
        false,
        "frame_lock",
        "Frame Lock",
        &cap_refs,
        &mut c_idx,
        cfg.frame_lock != saved_cfg.frame_lock,
    );
    if f_fps {
        *focus_key = "frame_lock".into();
    }
    if fps_rev {
        cfg.frame_lock = saved_cfg.frame_lock;
    } else if fps_chg {
        cfg.frame_lock = caps[c_idx];
        cfg.preset = HardwarePreset::Custom;
    }

    let tear_locked = cfg.frame_lock == FRAME_LOCK_VSYNC;
    let mod_tear = cfg.allow_tearing != saved_cfg.allow_tearing;
    let (c_tear, f_tear, r_tear) = console_toggle_row_ex(
        ui,
        pal,
        focus_key == "allow_tearing",
        tear_locked,
        "Low-Latency Immediate Present",
        &mut cfg.allow_tearing,
        mod_tear,
    );
    if f_tear {
        *focus_key = "allow_tearing".into();
    }
    if r_tear {
        cfg.allow_tearing = saved_cfg.allow_tearing;
    } else if c_tear {
        cfg.preset = HardwarePreset::Custom;
    }
    advanced_dropdown(ui, pal, cfg, focus_key, "display");
}

/// Renders upscaling, quality (auto-locked under Native), sharpening, DLSS 5, Reflex 2, and conditional Frame Gen.
fn draw_upscaling_tab(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    saved_cfg: &LauncherConfig,
    hw: &HardwareInfo,
    sl_ok: bool,
    fsr_ok: bool,
    focus_key: &mut String,
) {
    console_section_label(ui, pal, "Upscaling & Frame Generation");

    let u_labels: Vec<&str> = UpscalerChoice::ALL.iter().map(|u| u.label()).collect();
    let mut u_idx = UpscalerChoice::ALL.iter().position(|u| *u == cfg.upscaler).unwrap_or(0);
    let (u_chg, f_u, u_rev) = console_select_row(
        ui,
        pal,
        focus_key == "upscaler",
        false,
        "upscaler",
        "Super Resolution",
        &u_labels,
        &mut u_idx,
        cfg.upscaler != saved_cfg.upscaler,
    );
    if f_u {
        *focus_key = "upscaler".into();
    }
    if u_rev {
        cfg.upscaler = saved_cfg.upscaler;
    } else if u_chg {
        cfg.upscaler = UpscalerChoice::ALL[u_idx];
        cfg.preset = HardwarePreset::Custom;
    }

    let q_locked = cfg.upscaler == UpscalerChoice::Native;
    let q_labels: Vec<&str> = UpscaleQuality::ALL
        .iter()
        .map(|q| if q_locked { "Locked (Native)" } else { q.label() })
        .collect();
    let mut q_idx = UpscaleQuality::ALL.iter().position(|q| *q == cfg.upscale_quality).unwrap_or(0);
    let (q_chg, f_q, q_rev) = console_select_row(
        ui,
        pal,
        focus_key == "upscale_quality",
        q_locked,
        "upscale_quality",
        "Upscale Quality",
        &q_labels,
        &mut q_idx,
        cfg.upscale_quality != saved_cfg.upscale_quality,
    );
    if f_q {
        *focus_key = "upscale_quality".into();
    }
    if q_rev {
        cfg.upscale_quality = saved_cfg.upscale_quality;
    } else if q_chg && !q_locked {
        cfg.upscale_quality = UpscaleQuality::ALL[q_idx];
        cfg.preset = HardwarePreset::Custom;
    }

    let sharp_disp = format!("{:.2}", cfg.sharpening);
    let mod_sharp = (cfg.sharpening - saved_cfg.sharpening).abs() > 0.001;
    let (c_sharp, f_sharp, r_sharp) = console_slider_row_ex(
        ui,
        pal,
        focus_key == "sharpening",
        false,
        "Sharpening",
        &mut cfg.sharpening,
        0.0..=1.0,
        &sharp_disp,
        mod_sharp,
    );
    if f_sharp {
        *focus_key = "sharpening".into();
    }
    if r_sharp {
        cfg.sharpening = saved_cfg.sharpening;
    } else if c_sharp {
        cfg.preset = HardwarePreset::Custom;
    }

    const DLSS_PRESETS: [(&str, &str); 6] = [
        ("auto", "Auto (per quality mode)"),
        ("K", "K (sharpest, DLAA to Balanced)"),
        ("M", "M (Performance)"),
        ("L", "L (Ultra Performance)"),
        ("J", "J"),
        ("E", "E (older, softer)"),
    ];
    let dp_locked = matches!(cfg.upscaler, UpscalerChoice::Native | UpscalerChoice::AmdFsr | UpscalerChoice::IntelXess);
    let dp_labels: Vec<&str> = DLSS_PRESETS.iter().map(|(_, l)| if dp_locked { "DLSS only" } else { *l }).collect();
    let mut dp_idx = DLSS_PRESETS
        .iter()
        .position(|(k, _)| k.eq_ignore_ascii_case(cfg.dlss_preset.trim()))
        .unwrap_or(0);
    let (dp_chg, f_dp, dp_rev) = console_select_row(
        ui,
        pal,
        focus_key == "dlss_preset",
        dp_locked,
        "dlss_preset",
        "DLSS Preset",
        &dp_labels,
        &mut dp_idx,
        cfg.dlss_preset != saved_cfg.dlss_preset,
    );
    if f_dp {
        *focus_key = "dlss_preset".into();
    }
    if dp_rev {
        cfg.dlss_preset = saved_cfg.dlss_preset.clone();
    } else if dp_chg && !dp_locked {
        cfg.dlss_preset = DLSS_PRESETS[dp_idx].0.to_owned();
        cfg.preset = HardwarePreset::Custom;
    }

    let fg_resolved = cfg.resolve_frame_gen(hw, sl_ok, fsr_ok);
    let vsync_locks = cfg.frame_lock == FRAME_LOCK_VSYNC;
    let fg_strings: Vec<String> = FrameGenChoice::ALL
        .iter()
        .map(|f| {
            if *f == FrameGenChoice::Auto && cfg.frame_gen == FrameGenChoice::Auto && fg_resolved.active {
                format!("Auto -> {} ({}x)", fg_resolved.engine_name, fg_resolved.effective_mult)
            } else {
                f.label().to_owned()
            }
        })
        .collect();
    let fg_refs: Vec<&str> = fg_strings.iter().map(String::as_str).collect();
    let mut fg_idx = FrameGenChoice::ALL.iter().position(|f| *f == cfg.frame_gen).unwrap_or(0);
    let (fg_chg, f_fg, fg_rev) = console_select_row(
        ui,
        pal,
        focus_key == "frame_gen",
        vsync_locks,
        "frame_gen",
        "Frame Generation",
        &fg_refs,
        &mut fg_idx,
        cfg.frame_gen != saved_cfg.frame_gen,
    );
    if f_fg {
        *focus_key = "frame_gen".into();
    }
    if fg_rev {
        cfg.frame_gen = saved_cfg.frame_gen;
    } else if fg_chg && !vsync_locks {
        cfg.frame_gen = FrameGenChoice::ALL[fg_idx];
        cfg.preset = HardwarePreset::Custom;
    }

    if cfg.frame_gen != FrameGenChoice::Off && fg_resolved.active {
        let mults = [2u32, 3, 4, 8];
        let allowed_mults: Vec<u32> = mults.into_iter().filter(|m| *m <= fg_resolved.max_mult).collect();
        let mult_strs: Vec<String> = allowed_mults.iter().map(|m| format!("{m}x")).collect();
        let mult_refs: Vec<&str> = mult_strs.iter().map(String::as_str).collect();
        let mut m_idx = allowed_mults.iter().position(|m| *m == fg_resolved.effective_mult).unwrap_or(0);
        let (m_chg, f_m, m_rev) = console_segmented_row(
            ui,
            pal,
            focus_key == "fg_mult",
            false,
            "FG Multiplier",
            &mult_refs,
            &mut m_idx,
            cfg.frame_gen_multiplier != saved_cfg.frame_gen_multiplier,
        );
        if f_m {
            *focus_key = "fg_mult".into();
        }
        if m_rev {
            cfg.frame_gen_multiplier = saved_cfg.frame_gen_multiplier;
        } else if m_chg && !allowed_mults.is_empty() {
            cfg.frame_gen_multiplier = allowed_mults[m_idx];
            cfg.preset = HardwarePreset::Custom;
        }
        if hw.vram_mb <= 7_000 && fg_resolved.effective_mult > 2 {
            let yellow = Color32::from_rgb(255, 212, 72);
            ui.label(
                RichText::new(crate::i18n::translate_ui("6 GB VRAM warning: 3x/4x Frame Gen adds ~620+ MB VRAM and can trigger a 5-FPS WDDM spill; use 2x or Off."))
                    .size(11.0)
                    .color(yellow),
            );
        } else if fg_resolved.effective_mult >= 3
            && (hw.cpu_tier() <= crate::gpu::CpuTier::Mid6C12T || hw.vram_mb <= 10_500)
        {
            let yellow = Color32::from_rgb(255, 212, 72);
            ui.label(
                RichText::new(crate::i18n::translate_ui("3x/4x Frame Gen needs >=30 raw FPS to avoid heavy temporal ghosting; 2x is recommended on <=6C CPUs / <=10 GB cards."))
                    .size(11.0)
                    .color(yellow),
            );
        }
        // A multiplier past the screen's refresh is kept as asked; the note says what is shown.
        let hz = crate::gpu::normalize_refresh_hz(hw.refresh_hz);
        let title_fps = if (1..=crate::config::FRAME_LOCK_MAX_CAP).contains(&cfg.frame_lock) {
            cfg.frame_lock.clamp(crate::config::FG_MIN_TITLE_FPS, hz)
        } else {
            crate::config::FG_MIN_TITLE_FPS
        };
        let mult = fg_resolved.effective_mult;
        if title_fps * mult > hz {
            ui.label(
                RichText::new(format!(
                    "{mult}x exceeds this screen's {hz} Hz: {}x shown per game frame at {title_fps} FPS, no visible gain.",
                    (hz / title_fps).max(1)
                ))
                .size(11.0)
                .color(pal.text_muted),
            );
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
        let sr_labels = ["Off", "Performance", "Precision"];
        let mut sr_idx = SR_MODES.iter().position(|(k, _)| *k == cfg.dlssg_sm86_sr.as_str()).unwrap_or(0);
        let (sr_chg, f_sr, sr_rev) = console_segmented_row(
            ui,
            pal,
            focus_key == "dlssg_sm86_sr",
            !cfg.dlssg_sm86_enabled,
            "RTX 20/30 DLSS Speed-Up",
            &sr_labels,
            &mut sr_idx,
            cfg.dlssg_sm86_sr != saved_cfg.dlssg_sm86_sr,
        );
        if f_sr {
            *focus_key = "dlssg_sm86_sr".into();
        }
        if sr_rev {
            cfg.dlssg_sm86_sr = saved_cfg.dlssg_sm86_sr.clone();
        } else if sr_chg && cfg.dlssg_sm86_enabled {
            cfg.dlssg_sm86_sr = SR_MODES[sr_idx].0.to_owned();
            cfg.preset = HardwarePreset::Custom;
        }
    }

    let mod_hud = cfg.hudless_fg != saved_cfg.hudless_fg;
    let (c_hud, f_hud, r_hud) = console_toggle_row_ex(
        ui,
        pal,
        focus_key == "hudless_fg",
        false,
        "HUD-less Frame Preservation",
        &mut cfg.hudless_fg,
        mod_hud,
    );
    if f_hud {
        *focus_key = "hudless_fg".into();
    }
    if r_hud {
        cfg.hudless_fg = saved_cfg.hudless_fg;
    } else if c_hud {
        cfg.preset = HardwarePreset::Custom;
    }

    let reflex_vals = ["off", "on", "boost"];
    let reflex_labels = ["Off", "On", "On + Boost"];
    let mut r_idx = reflex_vals.iter().position(|v| *v == cfg.reflex_mode.as_str()).unwrap_or(1);
    let (r_chg, f_ref, r_rev) = console_segmented_row(
        ui,
        pal,
        focus_key == "reflex",
        false,
        "NVIDIA Reflex",
        &reflex_labels,
        &mut r_idx,
        cfg.reflex_mode != saved_cfg.reflex_mode,
    );
    if f_ref {
        *focus_key = "reflex".into();
    }
    if r_rev {
        cfg.reflex_mode = saved_cfg.reflex_mode.clone();
    } else if r_chg {
        cfg.reflex_mode = reflex_vals[r_idx].to_owned();
        cfg.preset = HardwarePreset::Custom;
    }

    // --- DLSS Ray Reconstruction, DLSS 5 Neural Rendering, Reflex 2 Frame Warp ---
    let nv = hw.vendor == GpuVendor::Nvidia;
    let mod_rr = cfg.dlss_ray_reconstruction != saved_cfg.dlss_ray_reconstruction;
    let (c_rr, f_rr, r_rr) = console_toggle_row_ex(
        ui, pal, focus_key == "dlss_rr", !nv, "DLSS Ray Reconstruction",
        &mut cfg.dlss_ray_reconstruction, mod_rr,
    );
    if f_rr {
        *focus_key = "dlss_rr".into();
    }
    if r_rr {
        cfg.dlss_ray_reconstruction = saved_cfg.dlss_ray_reconstruction;
    } else if c_rr {
        cfg.preset = HardwarePreset::Custom;
    }
    let mod_nr = cfg.dlss_neural_rendering != saved_cfg.dlss_neural_rendering;
    let (c_nr, f_nr, r_nr) = console_toggle_row_ex(
        ui, pal, focus_key == "dlss_nr", !nv, "DLSS 5 Neural Rendering",
        &mut cfg.dlss_neural_rendering, mod_nr,
    );
    if f_nr {
        *focus_key = "dlss_nr".into();
    }
    if r_nr {
        cfg.dlss_neural_rendering = saved_cfg.dlss_neural_rendering;
    } else if c_nr {
        cfg.preset = HardwarePreset::Custom;
    }
    if cfg.dlss_neural_rendering {
        let nr_vals = [100u32, 75, 50, 25];
        let nr_labels = ["100%", "75%", "50%", "25%"];
        let mut nr_idx = nr_vals.iter().position(|v| *v == cfg.dlss_neural_rendering_scale).unwrap_or(0);
        let (n_chg, f_ns, n_rev) = console_segmented_row(
            ui, pal, focus_key == "dlss_nr_scale", false, "Neural Rendering Scale",
            &nr_labels, &mut nr_idx, cfg.dlss_neural_rendering_scale != saved_cfg.dlss_neural_rendering_scale,
        );
        if f_ns {
            *focus_key = "dlss_nr_scale".into();
        }
        if n_rev {
            cfg.dlss_neural_rendering_scale = saved_cfg.dlss_neural_rendering_scale;
        } else if n_chg {
            cfg.dlss_neural_rendering_scale = nr_vals[nr_idx];
        }
        let mut ni_idx = nr_vals.iter().position(|v| *v == cfg.dlss_neural_rendering_intensity).unwrap_or(0);
        let (i_chg, f_ni, i_rev) = console_segmented_row(
            ui, pal, focus_key == "dlss_nr_intensity", false, "Neural Rendering Intensity",
            &nr_labels, &mut ni_idx, cfg.dlss_neural_rendering_intensity != saved_cfg.dlss_neural_rendering_intensity,
        );
        if f_ni {
            *focus_key = "dlss_nr_intensity".into();
        }
        if i_rev {
            cfg.dlss_neural_rendering_intensity = saved_cfg.dlss_neural_rendering_intensity;
        } else if i_chg {
            cfg.dlss_neural_rendering_intensity = nr_vals[ni_idx];
        }
    }
    let fw_labels = ["Auto", "Off", "On"];
    let mut fw_idx = match cfg.reflex_frame_warp {
        TriState::Auto => 0,
        TriState::Off => 1,
        TriState::On => 2,
    };
    let (fw_chg, f_fw, fw_rev) = console_segmented_row(
        ui, pal, focus_key == "frame_warp", !nv, "NVIDIA Reflex 2 Frame Warp",
        &fw_labels, &mut fw_idx, cfg.reflex_frame_warp != saved_cfg.reflex_frame_warp,
    );
    if f_fw {
        *focus_key = "frame_warp".into();
    }
    if fw_rev {
        cfg.reflex_frame_warp = saved_cfg.reflex_frame_warp;
    } else if fw_chg {
        cfg.reflex_frame_warp = [TriState::Auto, TriState::Off, TriState::On][fw_idx];
        cfg.preset = HardwarePreset::Custom;
    }
    if cfg.reflex_frame_warp == TriState::On {
        let reach_vals = [0u32, 10, 15, 19, 25, 30, 40];
        let reach_labels = ["Auto", "1.0 deg", "1.5 deg", "1.9 deg", "2.5 deg", "3.0 deg", "4.0 deg"];
        let mut r_i = reach_vals.iter().position(|v| *v == cfg.frame_warp_reach).unwrap_or(0);
        let (r_chg2, f_rc, r_rev2) = console_select_row(
            ui, pal, focus_key == "frame_warp_reach", false, "frame_warp_reach", "Frame Warp Reach",
            &reach_labels, &mut r_i, cfg.frame_warp_reach != saved_cfg.frame_warp_reach,
        );
        if f_rc {
            *focus_key = "frame_warp_reach".into();
        }
        if r_rev2 {
            cfg.frame_warp_reach = saved_cfg.frame_warp_reach;
        } else if r_chg2 {
            cfg.frame_warp_reach = reach_vals[r_i];
        }
    }

    advanced_dropdown(ui, pal, cfg, focus_key, "upscaling");
}

/// Renders world lighting, shadow cascades, reflections, water quality, RT switches, and post-processing switches.
fn draw_lighting_tab(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    saved_cfg: &LauncherConfig,
    hw: &HardwareInfo,
    focus_key: &mut String,
) {
    console_section_label(ui, pal, "Lighting, Shadows & Reflections");
    let tiers = ["Low", "Medium", "High", "Ultra"];

    let mut sh_idx = (cfg.shadow_quality as usize).min(3);
    let (sh_chg, f_sh, sh_rev) = console_segmented_row(
        ui,
        pal,
        focus_key == "shadow_quality",
        false,
        "Shadow Quality",
        &tiers,
        &mut sh_idx,
        cfg.shadow_quality != saved_cfg.shadow_quality,
    );
    if f_sh {
        *focus_key = "shadow_quality".into();
    }
    if sh_rev {
        cfg.shadow_quality = saved_cfg.shadow_quality;
    } else if sh_chg {
        cfg.shadow_quality = sh_idx as u8;
        cfg.preset = HardwarePreset::Custom;
    }

    let mut rf_idx = (cfg.reflection_quality as usize).min(3);
    let (rf_chg, f_rf, rf_rev) = console_segmented_row(
        ui,
        pal,
        focus_key == "reflection_quality",
        false,
        "Reflection Quality",
        &tiers,
        &mut rf_idx,
        cfg.reflection_quality != saved_cfg.reflection_quality,
    );
    if f_rf {
        *focus_key = "reflection_quality".into();
    }
    if rf_rev {
        cfg.reflection_quality = saved_cfg.reflection_quality;
    } else if rf_chg {
        cfg.reflection_quality = rf_idx as u8;
        cfg.preset = HardwarePreset::Custom;
    }

    let water_opts = ["Normal", "High (SSR)"];
    let mut w_idx = if cfg.water_quality > 0 { 1 } else { 0 };
    let (w_chg, f_w, w_rev) = console_segmented_row(
        ui,
        pal,
        focus_key == "water_quality",
        false,
        "Water Reflections",
        &water_opts,
        &mut w_idx,
        (cfg.water_quality > 0) != (saved_cfg.water_quality > 0),
    );
    if f_w {
        *focus_key = "water_quality".into();
    }
    if w_rev {
        cfg.water_quality = saved_cfg.water_quality;
    } else if w_chg {
        cfg.water_quality = if w_idx == 1 { 1 } else { 0 };
        cfg.preset = HardwarePreset::Custom;
    }

    let rt_locked = !hw.dxr_supported || hw.is_8gb_tier() || hw.vram_mb < 9_500;
    let mod_rt = cfg.ray_tracing != saved_cfg.ray_tracing;
    let (c_rt, f_rt, r_rt) = console_toggle_row_ex(
        ui,
        pal,
        focus_key == "ray_tracing",
        rt_locked,
        "Ray-Traced Lighting (DXR)",
        &mut cfg.ray_tracing,
        mod_rt,
    );
    if f_rt {
        *focus_key = "ray_tracing".into();
    }
    if r_rt {
        cfg.ray_tracing = saved_cfg.ray_tracing;
    } else if c_rt {
        cfg.preset = HardwarePreset::Custom;
    }
    if rt_locked {
        ui.label(
            RichText::new(crate::i18n::translate_ui("Locked off on <=8 GB VRAM / <=8 GB RAM or non-DXR GPUs to prevent RT VRAM spills."))
                .size(11.0)
                .color(pal.peach),
        );
    }

    let mod_sr = cfg.shader_replace_enabled != saved_cfg.shader_replace_enabled;
    let (c_sr, f_sr, r_sr) = console_toggle_row_ex(
        ui,
        pal,
        focus_key == "shader_replace",
        false,
        "Enhanced Surface Shaders",
        &mut cfg.shader_replace_enabled,
        mod_sr,
    );
    if f_sr {
        *focus_key = "shader_replace".into();
    }
    if r_sr {
        cfg.shader_replace_enabled = saved_cfg.shader_replace_enabled;
    } else if c_sr {
        cfg.preset = HardwarePreset::Custom;
    }

    let mod_mb = cfg.motion_blur != saved_cfg.motion_blur;
    let (c_mb, f_mb, r_mb) = console_toggle_row_ex(
        ui,
        pal,
        focus_key == "motion_blur",
        false,
        "Motion Blur",
        &mut cfg.motion_blur,
        mod_mb,
    );
    if f_mb {
        *focus_key = "motion_blur".into();
    }
    if r_mb {
        cfg.motion_blur = saved_cfg.motion_blur;
    } else if c_mb {
        cfg.preset = HardwarePreset::Custom;
    }

    console_section_label(ui, pal, "Post-Processing Effects");
    let tri_opts = ["Auto", "Off", "On"];
    for (fk, label, val, saved_val) in [
        ("postfx_depth_of_field", "Depth of field", &mut cfg.postfx_depth_of_field, saved_cfg.postfx_depth_of_field),
        ("postfx_aim_vignette", "Aim and speed vignette", &mut cfg.postfx_aim_vignette, saved_cfg.postfx_aim_vignette),
    ] {
        let mut idx = TriState::ALL.iter().position(|t| *t == *val).unwrap_or(0);
        let (chg, f, rev) = console_segmented_row(
            ui,
            pal,
            *focus_key == fk,
            false,
            label,
            &tri_opts,
            &mut idx,
            *val != saved_val,
        );
        if f {
            *focus_key = fk.to_owned();
        }
        if rev {
            *val = saved_val;
        } else if chg {
            *val = TriState::ALL[idx];
            cfg.preset = HardwarePreset::Custom;
        }
    }

    advanced_dropdown(ui, pal, cfg, focus_key, "lighting");
}

/// Renders CPU-bound crowd/traffic sliders, LODs, culling, texture detail, and filtering.
fn draw_cpu_textures_tab(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    saved_cfg: &LauncherConfig,
    focus_key: &mut String,
) {
    console_section_label(ui, pal, "World & CPU-Bound Settings");

    let draw_str = format!("{:.2}x", cfg.draw_scale);
    let mod_draw = (cfg.draw_scale - saved_cfg.draw_scale).abs() > 0.001;
    let (c_draw, f_draw, r_draw) = console_slider_row_ex(
        ui,
        pal,
        focus_key == "draw_scale",
        false,
        "World Draw Scale",
        &mut cfg.draw_scale,
        0.20..=1.50,
        &draw_str,
        mod_draw,
    );
    if f_draw {
        *focus_key = "draw_scale".into();
    }
    if r_draw {
        cfg.draw_scale = saved_cfg.draw_scale;
    } else if c_draw {
        cfg.preset = HardwarePreset::Custom;
    }

    let crowd_str = format!("{:.2}x", cfg.crowd_density);
    let mod_crowd = (cfg.crowd_density - saved_cfg.crowd_density).abs() > 0.001;
    let (c_crowd, f_crowd, r_crowd) = console_slider_row_ex(
        ui,
        pal,
        focus_key == "crowd_density",
        false,
        "Crowd Density",
        &mut cfg.crowd_density,
        0.0..=1.50,
        &crowd_str,
        mod_crowd,
    );
    if f_crowd {
        *focus_key = "crowd_density".into();
    }
    if r_crowd {
        cfg.crowd_density = saved_cfg.crowd_density;
    } else if c_crowd {
        cfg.preset = HardwarePreset::Custom;
    }

    let traffic_str = format!("{:.2}x", cfg.traffic_density);
    let mod_traffic = (cfg.traffic_density - saved_cfg.traffic_density).abs() > 0.001;
    let (c_traffic, f_traffic, r_traffic) = console_slider_row_ex(
        ui,
        pal,
        focus_key == "traffic_density",
        false,
        "Traffic Density",
        &mut cfg.traffic_density,
        0.0..=1.50,
        &traffic_str,
        mod_traffic,
    );
    if f_traffic {
        *focus_key = "traffic_density".into();
    }
    if r_traffic {
        cfg.traffic_density = saved_cfg.traffic_density;
    } else if c_traffic {
        cfg.preset = HardwarePreset::Custom;
    }

    let lod_str = format!("{:.2}x", cfg.lod_scale);
    let mod_lod = (cfg.lod_scale - saved_cfg.lod_scale).abs() > 0.001;
    let (c_lod, f_lod, r_lod) = console_slider_row_ex(
        ui,
        pal,
        focus_key == "lod_scale",
        false,
        "World LOD Scale",
        &mut cfg.lod_scale,
        0.25..=1.20,
        &lod_str,
        mod_lod,
    );
    if f_lod {
        *focus_key = "lod_scale".into();
    }
    if r_lod {
        cfg.lod_scale = saved_cfg.lod_scale;
    } else if c_lod {
        cfg.preset = HardwarePreset::Custom;
    }

    let grs_str = format!("{:.2}", cfg.grass_lod);
    let mod_grs = (cfg.grass_lod - saved_cfg.grass_lod).abs() > 0.001;
    let (c_grs, f_grs, r_grs) = console_slider_row_ex(
        ui,
        pal,
        focus_key == "grass_lod",
        false,
        "Grass Density",
        &mut cfg.grass_lod,
        0.0..=1.0,
        &grs_str,
        mod_grs,
    );
    if f_grs {
        *focus_key = "grass_lod".into();
    }
    if r_grs {
        cfg.grass_lod = saved_cfg.grass_lod;
    } else if c_grs {
        cfg.preset = HardwarePreset::Custom;
    }

    let cull_str = format!("{:.2}", cfg.small_cull_threshold);
    let mod_cull = (cfg.small_cull_threshold - saved_cfg.small_cull_threshold).abs() > 0.001;
    let (c_cull, f_cull, r_cull) = console_slider_row_ex(
        ui,
        pal,
        focus_key == "small_cull",
        false,
        "Small Object Culling",
        &mut cfg.small_cull_threshold,
        0.5..=5.0,
        &cull_str,
        mod_cull,
    );
    if f_cull {
        *focus_key = "small_cull".into();
    }
    if r_cull {
        cfg.small_cull_threshold = saved_cfg.small_cull_threshold;
    } else if c_cull {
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
    // The runtime's three streaming levels (`config::texture_detail_levels`).
    let tex_dims = [(0u32, "Full"), (2048, "1 Level Down"), (1024, "2 Levels Down")];
    let tex_labels = tex_dims.map(|(_, l)| l);
    let mut t_idx = usize::from(crate::config::texture_detail_levels(cfg.texture_max_dim));
    let (tex_chg, f_tex, tex_rev) = console_segmented_row(
        ui,
        pal,
        focus_key == "texture_max_dim",
        false,
        "Texture Detail",
        &tex_labels,
        &mut t_idx,
        cfg.texture_max_dim != saved_cfg.texture_max_dim,
    );
    if f_tex {
        *focus_key = "texture_max_dim".into();
    }
    if tex_rev {
        cfg.texture_max_dim = saved_cfg.texture_max_dim;
    } else if tex_chg {
        cfg.texture_max_dim = tex_dims[t_idx].0;
        cfg.preset = HardwarePreset::Custom;
    }

    let af_vals = [1u32, 4, 8, 16];
    let af_labels = ["Off", "4x", "8x", "16x"];
    let mut af_idx = af_vals.iter().position(|a| *a == cfg.anisotropic).unwrap_or(3);
    let (af_chg, f_af, af_rev) = console_segmented_row(
        ui,
        pal,
        focus_key == "anisotropic",
        false,
        "Anisotropic Filtering",
        &af_labels,
        &mut af_idx,
        cfg.anisotropic != saved_cfg.anisotropic,
    );
    if f_af {
        *focus_key = "anisotropic".into();
    }
    if af_rev {
        cfg.anisotropic = saved_cfg.anisotropic;
    } else if af_chg {
        cfg.anisotropic = af_vals[af_idx];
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
    let mip_labels: Vec<&str> = mip_vals.iter().map(|(_, s)| *s).collect();
    let mut mip_idx = mip_vals
        .iter()
        .enumerate()
        .min_by(|(_, (a, _)), (_, (b, _))| (a - cfg.mip_lod_bias).abs().total_cmp(&(b - cfg.mip_lod_bias).abs()))
        .map_or(1, |(i, _)| i);
    let (mip_chg, f_bias, mip_rev) = console_select_row(
        ui,
        pal,
        focus_key == "mip_lod_bias",
        false,
        "mip_lod_bias",
        "Texture Mip LOD Bias",
        &mip_labels,
        &mut mip_idx,
        (cfg.mip_lod_bias - saved_cfg.mip_lod_bias).abs() > 0.001,
    );
    if f_bias {
        *focus_key = "mip_lod_bias".into();
    }
    if mip_rev {
        cfg.mip_lod_bias = saved_cfg.mip_lod_bias;
    } else if mip_chg {
        cfg.mip_lod_bias = mip_vals[mip_idx].0;
        cfg.preset = HardwarePreset::Custom;
    }
    advanced_dropdown(ui, pal, cfg, focus_key, "textures");
}
