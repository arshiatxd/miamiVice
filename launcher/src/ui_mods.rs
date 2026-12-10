use egui::{Align, CornerRadius, Frame, Layout, Margin, RichText, Stroke, Ui, Vec2};

use crate::config::LauncherConfig;
use crate::descriptions::describe_setting;
use crate::gpu::HardwareInfo;
use crate::runner::{ExternalMod, mods_dir, open_folder, scan_external_mods, toggle_external_mod};
use crate::theme::{
    Palette, console_detail_pane, console_section_label, console_stepper_row, console_toggle_row,
    rounded_card, save_apply_btn, soft_btn,
};

// --- Mod Manager Panel ---
/// Renders console-style built-in gameplay enhancements, prompt overrides, and external plugins.
pub fn draw_mods_panel(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    external_mods: &mut Vec<ExternalMod>,
    focus_key: &mut String,
    on_save_apply: &mut bool,
    toast_out: &mut Option<String>,
) {
    let (sl_ok, fsr_ok) = cfg.sdk_presence();
    if !matches!(
        focus_key.as_str(),
        "mod_menu" | "first_person" | "direct_mouse" | "map_mouse" | "skip_intro" | "hudless_fg" | "prompts"
    ) {
        *focus_key = "mod_menu".into();
    }

    rounded_card(ui, pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Built-In Mods & Gameplay Hooks").size(14.5).strong().color(pal.pink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(save_apply_btn(pal)).clicked() {
                    *on_save_apply = true;
                }
            });
        });
        ui.add_space(10.0);

        let avail_w = ui.available_width();
        let left_w = (avail_w * 0.60).clamp(320.0, 480.0);
        let right_w = (avail_w - left_w - 14.0).max(220.0);

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 300.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_min_width(left_w);
                    ui.set_max_width(left_w);
                    console_section_label(ui, pal, "Native Runtime Enhancements");

                let (_, f_mm) = console_toggle_row(ui, pal, focus_key == "mod_menu", false, "In-Game Mod Menu Overlay (F2)", &mut cfg.enable_mod_menu);
                if f_mm { *focus_key = "mod_menu".into(); }

                let (_, f_fp) = console_toggle_row(ui, pal, focus_key == "first_person", false, "First-Person Camera (F7)", &mut cfg.mod_first_person);
                if f_fp { *focus_key = "first_person".into(); }

                let (_, f_dm) = console_toggle_row(ui, pal, focus_key == "direct_mouse", false, "Direct 1:1 Mouse Camera", &mut cfg.mod_direct_mouse);
                if f_dm { *focus_key = "direct_mouse".into(); }

                let (_, f_map) = console_toggle_row(ui, pal, focus_key == "map_mouse", false, "World Map Mouse Navigation", &mut cfg.mod_map_mouse);
                if f_map { *focus_key = "map_mouse".into(); }

                let (_, f_skip) = console_toggle_row(ui, pal, focus_key == "skip_intro", false, "Skip Boot Intro (-skipToIIS)", &mut cfg.mod_skip_intro);
                if f_skip { *focus_key = "skip_intro".into(); }

                let (_, f_hud) = console_toggle_row(ui, pal, focus_key == "hudless_fg", false, "HUD-less Frame Preservation", &mut cfg.hudless_fg);
                if f_hud { *focus_key = "hudless_fg".into(); }

                let opts = [("auto", "Auto-Detect"), ("keys", "PC Keyboard"), ("xbox", "Xbox Icons"), ("playstation", "PlayStation")];
                let p_idx = opts.iter().position(|(k, _)| *k == cfg.mod_prompts.as_str()).unwrap_or(0);
                let (d_pr, f_pr) = console_stepper_row(ui, pal, focus_key == "prompts", false, "On-Screen Button Prompts", opts[p_idx].1, p_idx, opts.len());
                if f_pr { *focus_key = "prompts".into(); }
                if d_pr != 0 {
                    let next = (p_idx as i32 + d_pr).rem_euclid(opts.len() as i32) as usize;
                    cfg.mod_prompts = opts[next].0.to_owned();
                }

                let weathers = [("auto", "Auto"), ("on", "On"), ("off", "Off")];
                let w_idx = weathers.iter().position(|(k, _)| *k == cfg.dynamic_weather.as_str()).unwrap_or(0);
                let (d_w, f_w) = console_stepper_row(ui, pal, focus_key == "dynamic_weather", false, "Dynamic Weather", weathers[w_idx].1, w_idx, weathers.len());
                if f_w { *focus_key = "dynamic_weather".into(); }
                if d_w != 0 {
                    let next = (w_idx as i32 + d_w).rem_euclid(weathers.len() as i32) as usize;
                    cfg.dynamic_weather = weathers[next].0.to_owned();
                }
            },
            );

            ui.add_space(14.0);
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, 300.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_min_width(right_w);
                    ui.set_max_width(right_w);
                    let doc = describe_setting(focus_key, cfg, hw, sl_ok, fsr_ok);
                    console_detail_pane(ui, pal, &doc, cfg, hw);
                },
            );
        });
    });

    ui.add_space(12.0);
    rounded_card(ui, pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("External Plugins & ASI / DLL Mods").size(14.5).strong().color(pal.pink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(soft_btn("Open Mods Folder", pal)).clicked() {
                    let mdir = mods_dir(&cfg.runtime_dir);
                    let _ = std::fs::create_dir_all(&mdir);
                    open_folder(&mdir);
                }
                if ui.add(soft_btn("Refresh List", pal)).clicked() {
                    *external_mods = scan_external_mods(&cfg.runtime_dir);
                }
            });
        });
        ui.add_space(6.0);
        if external_mods.is_empty() {
            Frame::new()
                .fill(pal.card_alt.gamma_multiply(0.5))
                .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("No .dll or .asi files found in {}\\mods\\.", cfg.runtime_dir))
                            .size(12.0)
                            .color(pal.text_muted),
                    );
                });
        } else {
            let mut toggled: Option<ExternalMod> = None;
            for entry in external_mods.iter() {
                let mut checked = entry.enabled;
                if ui.checkbox(&mut checked, &entry.display_name).changed() {
                    toggled = Some(entry.clone());
                }
            }
            if let Some(entry) = toggled {
                match toggle_external_mod(&entry) {
                    Ok(()) => {
                        *external_mods = scan_external_mods(&cfg.runtime_dir);
                        *toast_out = Some(format!("{} {}.", if entry.enabled { "Disabled" } else { "Enabled" }, entry.display_name));
                    }
                    Err(e) => *toast_out = Some(e),
                }
            }
        }
    });
}
