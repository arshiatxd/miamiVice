use egui::{Align, CornerRadius, Frame, Layout, Margin, RichText, Stroke, Ui, Vec2};

use crate::config::LauncherConfig;
use crate::descriptions::describe_setting;
use crate::gpu::HardwareInfo;
use crate::runner::{ExternalMod, mods_dir, open_folder, scan_external_mods, toggle_external_mod};
use crate::theme::{
    Palette, console_detail_pane, console_section_label, console_stepper_row, console_subtabs,
    console_toggle_row, rounded_card, save_apply_btn, soft_btn,
};

/// A subtitle mod install or uninstall is running; its result, for the notification.
static SUB_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SUB_RESULT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// The Mod Manager's category tab, and whether the mods folder changed.
static MOD_TAB: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static LIB_DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn run_subtitle_job(job: impl FnOnce() -> Result<String, String> + Send + 'static) {
    if SUB_BUSY.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(move || {
        let msg = match job() {
            Ok(s) => s,
            Err(e) => e,
        };
        *SUB_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
        LIB_DIRTY.store(true, std::sync::atomic::Ordering::Release);
        SUB_BUSY.store(false, std::sync::atomic::Ordering::Release);
    });
}

/// The Subtitles card: one subtitle mod runs at a time, beside the game.
fn draw_subtitles(ui: &mut Ui, pal: &Palette, cfg: &mut LauncherConfig, toast_out: &mut Option<String>) {
    use crate::modmanifest::{SUBTITLE_MODS, find, install_from_setup, installable, is_installed, uninstall};
    if let Some(msg) = SUB_RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() {
        *toast_out = Some(msg);
    }
    let busy = SUB_BUSY.load(std::sync::atomic::Ordering::Acquire);
    if busy {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
    }
    let rt = cfg.runtime_dir.clone();
    ui.label(RichText::new("Subtitles").size(14.5).strong().color(pal.pink));
    ui.label(
        RichText::new("One subtitle mod runs at a time: it starts with the game and stops when the game ends. It is installed from the author's setup file only if the file's SHA-256 matches the checked release; the setup is unpacked, never run. Off on a fresh install.")
            .size(11.5)
            .color(pal.text_muted),
    );
    if busy {
        ui.label(RichText::new("Working... (unpacking can take a minute)").size(11.5).color(pal.peach));
    }
    ui.add_space(6.0);
    let purple = egui::Color32::from_rgb(0x8E, 0x5C, 0xD9);
    for m in SUBTITLE_MODS {
        let installed = is_installed(&rt, m);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(m.name).size(12.5).strong().color(pal.text));
            ui.label(RichText::new(format!("{} - {} - {}", m.language, m.version, m.license)).size(11.0).color(pal.text_muted));
            ui.hyperlink_to("Source", m.source_url);
        });
        ui.label(RichText::new(format!("By {}. {}", m.author, m.scan)).size(11.0).color(pal.text_muted));
        for n in m.notes {
            ui.label(RichText::new(format!("- {n}")).size(11.0).color(pal.text_muted));
        }
        ui.horizontal_wrapped(|ui| {
            if !installable(m) {
                ui.label(RichText::new("Not offered").size(11.5).color(pal.text_muted));
            } else if !installed {
                let btn = egui::Button::new(RichText::new("Install").color(egui::Color32::WHITE)).fill(pal.pink);
                if ui.add_enabled(!busy, btn).clicked()
                    && let Some(setup) = rfd::FileDialog::new()
                        .set_title(format!("Select {}", m.setup_file))
                        .add_filter("Setup", &["exe"])
                        .pick_file()
                {
                    let (rt2, id) = (rt.clone(), m.id);
                    run_subtitle_job(move || match find(id) {
                        Some(m) => install_from_setup(&rt2, m, &setup),
                        None => Err("Unknown subtitle mod.".into()),
                    });
                }
            } else {
                let mut active = cfg.subtitle_mod == m.id;
                if ui.checkbox(&mut active, "Active").changed() {
                    cfg.subtitle_mod = if active { m.id.to_owned() } else { String::new() };
                    *toast_out = Some(if active {
                        format!("{} starts with the game (the other subtitle mods stay off). Save to keep it.", m.name)
                    } else {
                        format!("{} is off. Save to keep it.", m.name)
                    });
                }
                let btn = egui::Button::new(RichText::new("Uninstall").color(egui::Color32::WHITE)).fill(purple);
                if ui.add_enabled(!busy, btn).clicked() {
                    if cfg.subtitle_mod == m.id {
                        cfg.subtitle_mod.clear();
                    }
                    let (rt2, id) = (rt.clone(), m.id);
                    run_subtitle_job(move || match find(id) {
                        Some(m) => uninstall(&rt2, m),
                        None => Err("Unknown subtitle mod.".into()),
                    });
                }
            }
        });
        ui.add_space(8.0);
    }
}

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
            ui.label(RichText::new("Mod Library (.dll / .asi)").size(14.5).strong().color(pal.pink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(soft_btn("Open Mods Folder", pal)).clicked() {
                    let mdir = mods_dir(&cfg.runtime_dir);
                    let _ = std::fs::create_dir_all(&mdir);
                    open_folder(&mdir);
                }
                if ui.add(soft_btn("Refresh List", pal)).clicked() {
                    *external_mods = scan_external_mods(&cfg.runtime_dir);
                }
                let busy = SUB_BUSY.load(std::sync::atomic::Ordering::Acquire);
                let install = egui::Button::new(RichText::new("Install Mod...").color(egui::Color32::WHITE)).fill(pal.pink);
                if ui.add_enabled(!busy, install).clicked()
                    && let Some(src) = rfd::FileDialog::new()
                        .set_title("Select a .dll or .asi mod")
                        .add_filter("Mod", &["dll", "asi"])
                        .pick_file()
                {
                    let rt = cfg.runtime_dir.clone();
                    let tab = MOD_TAB.load(std::sync::atomic::Ordering::Relaxed);
                    let cats = &crate::modlib::CATEGORIES;
                    let cat: &'static str = match cats.get(tab).copied() {
                        Some("All") | Some("Subtitles") | None => "Miscellaneous",
                        Some(c) => c,
                    };
                    run_subtitle_job(move || crate::modlib::install(&rt, &src, cat));
                }
            });
        });
        if LIB_DIRTY.swap(false, std::sync::atomic::Ordering::AcqRel) {
            *external_mods = scan_external_mods(&cfg.runtime_dir);
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let (txt, col) = if cfg.mod_loader_enabled {
                ("Mod loader installed: the game loads the .dll and .asi files in mods\\.", pal.cyan)
            } else {
                ("Mod loader removed: the game loads no mods.", pal.text_muted)
            };
            ui.label(RichText::new(txt).size(11.5).color(col));
            if cfg.mod_loader_enabled {
                if ui.add(soft_btn("Uninstall Mod Loader", pal)).clicked() {
                    cfg.mod_loader_enabled = false;
                    *toast_out = Some("Mod loader removed: the game loads no mods from the next launch. Save to keep it.".into());
                }
            } else if ui.add(soft_btn("Install Mod Loader", pal)).clicked() {
                cfg.mod_loader_enabled = true;
                *toast_out = Some("Mod loader installed: the game loads the mods in mods\\ from the next launch. Save to keep it.".into());
            }
        });
        ui.label(
            RichText::new("Install Mod hashes the file (SHA-256) and scans it with Windows Defender first; a threat stops the install. New mods go into the open category.")
                .size(11.0)
                .color(pal.text_muted),
        );
        let mut tab = MOD_TAB.load(std::sync::atomic::Ordering::Relaxed).min(crate::modlib::CATEGORIES.len() - 1);
        console_subtabs(ui, pal, &crate::modlib::CATEGORIES, &mut tab);
        MOD_TAB.store(tab, std::sync::atomic::Ordering::Relaxed);
        if crate::modlib::CATEGORIES[tab] == "Subtitles" {
            ui.label(RichText::new("Subtitle mods are in the Subtitles card below.").size(11.5).color(pal.text_muted));
        }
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
            let lib = crate::modlib::load(&cfg.runtime_dir);
            let busy = SUB_BUSY.load(std::sync::atomic::Ordering::Acquire);
            let purple = egui::Color32::from_rgb(0x8E, 0x5C, 0xD9);
            let mut shown = 0usize;
            for entry in external_mods.iter() {
                let cat = crate::modlib::category_of(&lib, &entry.display_name);
                if tab != 0 && crate::modlib::CATEGORIES[tab] != cat {
                    continue;
                }
                shown += 1;
                let info = lib.mods.iter().find(|e| e.file.eq_ignore_ascii_case(&entry.display_name)).cloned();
                ui.horizontal_wrapped(|ui| {
                    let mut checked = entry.enabled;
                    if ui.checkbox(&mut checked, &entry.display_name).changed() {
                        toggled = Some(entry.clone());
                    }
                    ui.label(RichText::new(&cat).size(11.0).color(pal.text_muted));
                    if let Some(i) = &info {
                        if !i.version.is_empty() {
                            ui.label(RichText::new(format!("v{}", i.version)).size(11.0).color(pal.text_muted));
                        }
                        if !i.scan.is_empty() {
                            ui.label(RichText::new(&i.scan).size(11.0).color(pal.text_muted));
                        }
                    }
                    let btn = egui::Button::new(RichText::new("Uninstall").color(egui::Color32::WHITE)).fill(purple);
                    if ui.add_enabled(!busy, btn).clicked() {
                        let (rt, file) = (cfg.runtime_dir.clone(), entry.display_name.clone());
                        run_subtitle_job(move || crate::modlib::uninstall(&rt, &file));
                    }
                    if let Some(i) = info.filter(|i| !i.update_repo.trim().is_empty())
                        && ui.add_enabled(!busy, soft_btn("Check for Updates", pal)).clicked()
                    {
                        run_subtitle_job(move || crate::modlib::check_update(&i));
                    }
                });
            }
            if shown == 0 {
                ui.label(RichText::new("No mods in this category.").size(11.5).color(pal.text_muted));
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

    ui.add_space(12.0);
    rounded_card(ui, pal, |ui| draw_subtitles(ui, pal, cfg, toast_out));
}
