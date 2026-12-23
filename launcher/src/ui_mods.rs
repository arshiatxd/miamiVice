use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Ui, Vec2};
use std::sync::{Arc, Mutex};

use crate::config::LauncherConfig;
use crate::descriptions::describe_setting;
use crate::gpu::HardwareInfo;
use crate::runner::{ExternalMod, mods_dir, open_folder, scan_external_mods, toggle_external_mod};
use crate::theme::{
    Palette, console_section_label, console_segmented_row, console_subtabs,
    console_toggle_row, rounded_card, save_apply_btn, soft_btn,
};

/// A mod install, uninstall or update check is running; its result, for the notification.
static JOB_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static JOB_RESULT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// The Mod Manager's category tab, and whether the mods folder changed.
static MOD_TAB: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static LIB_DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PENDING_ZIP_PREVIEW: std::sync::Mutex<Option<crate::modlib::ZipModPreview>> = std::sync::Mutex::new(None);
static MOD_SEARCH: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static ZIP_TARGET_OVERRIDE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Returns whether a mod install/uninstall/update job is currently running.
pub fn is_busy() -> bool {
    JOB_BUSY.load(std::sync::atomic::Ordering::Acquire)
}

fn run_mod_job(job: impl FnOnce() -> Result<String, String> + Send + 'static) {
    if JOB_BUSY.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(move || {
        let msg = match job() {
            Ok(s) => s,
            Err(e) => e,
        };
        *JOB_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
        LIB_DIRTY.store(true, std::sync::atomic::Ordering::Release);
        JOB_BUSY.store(false, std::sync::atomic::Ordering::Release);
    });
}

// --- Mod Manager Panel ---
/// Renders console-style built-in gameplay enhancements, prompt overrides, and external plugins.
pub fn draw_mods_panel(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    external_mods: &mut Vec<ExternalMod>,
    mod_updates: &Arc<Mutex<crate::modcatalog::ModUpdateState>>,
    live_watch: bool,
    focus_key: &mut String,
    on_save_apply: &mut bool,
    toast_out: &mut Option<String>,
) {
    let (sl_ok, fsr_ok) = cfg.sdk_presence();
    if !matches!(
        focus_key.as_str(),
        "first_person" | "direct_mouse" | "map_mouse" | "skip_intro" | "hudless_fg" | "prompts" | "dynamic_weather"
    ) {
        *focus_key = "first_person".into();
    }

    rounded_card(ui, pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Built-In Mods & Gameplay Hooks")).size(14.5).strong().color(pal.pink));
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
            let left = ui.allocate_ui_with_layout(
                Vec2::new(left_w, 300.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_min_width(left_w);
                    ui.set_max_width(left_w);
                    console_section_label(ui, pal, "Native Runtime Enhancements");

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

                let opts = [("auto", "Auto-Detect"), ("keys", "PC Keyboard"), ("xbox", "Xbox"), ("playstation", "PlayStation")];
                let opt_labels = ["Auto-Detect", "PC Keyboard", "Xbox", "PlayStation"];
                let mut p_idx = opts.iter().position(|(k, _)| *k == cfg.mod_prompts.as_str()).unwrap_or(0);
                let (p_chg, f_pr, _) = console_segmented_row(ui, pal, focus_key == "prompts", false, "On-Screen Button Prompts", &opt_labels, &mut p_idx, false);
                if f_pr { *focus_key = "prompts".into(); }
                if p_chg {
                    cfg.mod_prompts = opts[p_idx].0.to_owned();
                }

                let weathers = [("auto", "Auto"), ("on", "On"), ("off", "Off")];
                let w_labels = ["Auto", "On", "Off"];
                let mut w_idx = weathers.iter().position(|(k, _)| *k == cfg.dynamic_weather.as_str()).unwrap_or(0);
                let (w_chg, f_w, _) = console_segmented_row(ui, pal, focus_key == "dynamic_weather", false, "Dynamic Weather", &w_labels, &mut w_idx, false);
                if f_w { *focus_key = "dynamic_weather".into(); }
                if w_chg {
                    cfg.dynamic_weather = weathers[w_idx].0.to_owned();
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
                    crate::theme::sticky_detail_pane(ui, pal, &doc, cfg, hw, left.response.rect.height(), "mods_detail");
                },
            );
        });
    });

    ui.add_space(12.0);
    crate::ui_coop::draw_coop_card(ui, pal, cfg, toast_out);

    ui.add_space(12.0);
    draw_catalog(ui, pal, cfg, mod_updates, live_watch);

    ui.add_space(12.0);
    rounded_card(ui, pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Mod Library (.dll / .asi / .zip)")).size(14.5).strong().color(pal.pink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(soft_btn("Open Mods Folder", pal)).clicked() {
                    let mdir = mods_dir(&cfg.runtime_dir);
                    let _ = std::fs::create_dir_all(&mdir);
                    open_folder(&mdir);
                }
                if ui.add(soft_btn("Refresh List", pal)).clicked() {
                    *external_mods = scan_external_mods(&cfg.runtime_dir);
                }
                let busy = JOB_BUSY.load(std::sync::atomic::Ordering::Acquire);
                let install = egui::Button::new(RichText::new(crate::i18n::translate_ui("Install Mod (.dll/.asi/.zip)...")).color(egui::Color32::WHITE)).fill(pal.pink);
                if ui.add_enabled(!busy, install).clicked()
                    && let Some(src) = rfd::FileDialog::new()
                        .set_title("Select a .dll, .asi, or .zip mod package")
                        .add_filter("Mod Package", &["dll", "asi", "zip"])
                        .pick_file()
                {
                    if src.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
                        match crate::modlib::inspect_zip(&src) {
                            Ok(preview) => {
                                *PENDING_ZIP_PREVIEW.lock().unwrap_or_else(|e| e.into_inner()) = Some(preview);
                            }
                            Err(e) => *toast_out = Some(e),
                        }
                    } else {
                        let rt = cfg.runtime_dir.clone();
                        let tab = MOD_TAB.load(std::sync::atomic::Ordering::Relaxed);
                        let cats = &crate::modlib::CATEGORIES;
                        let cat: &'static str = match cats.get(tab).copied() {
                            Some("All") | None => "Miscellaneous",
                            Some(c) => c,
                        };
                        run_mod_job(move || crate::modlib::install(&rt, &src, cat));
                    }
                }
            });
        });

        // Support dragging and dropping a .zip, .dll, or .asi file anywhere onto the Mod Manager window.
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .filter(|p| {
                    p.extension().is_some_and(|e| {
                        e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("dll") || e.eq_ignore_ascii_case("asi")
                    })
                })
                .collect()
        });
        if let Some(drop_path) = dropped.into_iter().next() {
            if drop_path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
                match crate::modlib::inspect_zip(&drop_path) {
                    Ok(preview) => {
                        *PENDING_ZIP_PREVIEW.lock().unwrap_or_else(|e| e.into_inner()) = Some(preview);
                    }
                    Err(e) => *toast_out = Some(e),
                }
            } else if !JOB_BUSY.load(std::sync::atomic::Ordering::Acquire) {
                let rt = cfg.runtime_dir.clone();
                let tab = MOD_TAB.load(std::sync::atomic::Ordering::Relaxed);
                let cat: &'static str = crate::modlib::CATEGORIES.get(tab).copied().filter(|&c| c != "All").unwrap_or("Miscellaneous");
                run_mod_job(move || crate::modlib::install(&rt, &drop_path, cat));
            }
        }

        let zip_preview_opt = PENDING_ZIP_PREVIEW.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(preview) = zip_preview_opt {
            ui.add_space(6.0);
            let mut target_choice = ZIP_TARGET_OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if target_choice.is_empty() {
                target_choice = preview.detected_target.clone();
            }
            Frame::new()
                .fill(pal.card_alt.gamma_multiply(0.75))
                .stroke(Stroke::new(1.0_f32, pal.cyan.gamma_multiply(0.75)))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let tgt_label = if target_choice == "root" { "runtime root (plugins/ + scripts/)" } else { &target_choice };
                        ui.label(
                            RichText::new(format!(
                                "Scanned .zip · Primary: {} · Target: {} ({} files)",
                                preview.primary_file,
                                tgt_label,
                                preview.rel_files.len()
                            ))
                            .size(12.0)
                            .strong()
                            .color(pal.cyan),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(soft_btn("Cancel", pal)).clicked() {
                                *PENDING_ZIP_PREVIEW.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                *ZIP_TARGET_OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = String::new();
                            }
                            let busy = JOB_BUSY.load(std::sync::atomic::Ordering::Acquire);
                            if ui
                                .add_enabled(!busy, egui::Button::new(RichText::new(crate::i18n::translate_ui("Scan & Install .zip")).color(egui::Color32::WHITE)).fill(pal.pink))
                                .clicked()
                            {
                                let rt = cfg.runtime_dir.clone();
                                let zp = preview.zip_path.clone();
                                let chosen_target = target_choice.clone();
                                let tab = MOD_TAB.load(std::sync::atomic::Ordering::Relaxed);
                                let cat: &'static str = crate::modlib::CATEGORIES.get(tab).copied().filter(|&c| c != "All").unwrap_or("Miscellaneous");
                                *PENDING_ZIP_PREVIEW.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                *ZIP_TARGET_OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = String::new();
                                run_mod_job(move || crate::modlib::install_zip(&rt, &zp, cat, Some(&chosen_target)));
                            }
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(crate::i18n::translate_ui("Install to:")).size(11.0).color(pal.text_muted));
                        for (val, lbl) in [
                            ("root", "Root (multi-folder)"),
                            ("plugins", "plugins\\ (VISE)"),
                            ("mods", "mods\\ (Loader/ViceHook)"),
                            ("scripthook/shvi/plugins", "shvi\\plugins\\ (ScriptHook VI)"),
                        ] {
                            let active = target_choice == val;
                            if ui.selectable_label(active, lbl).clicked() {
                                *ZIP_TARGET_OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = val.to_owned();
                            }
                        }
                    });
                    if !preview.warnings.is_empty() {
                        ui.label(RichText::new(preview.warnings.join(" ")).size(11.0).color(pal.peach));
                    }
                    ui.label(
                        RichText::new(format!("Contents: {}", preview.rel_files.iter().take(6).cloned().collect::<Vec<_>>().join(", ")))
                            .size(10.5)
                            .color(pal.text_muted),
                    );
                });
        }
        if let Some(msg) = JOB_RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() {
            *toast_out = Some(msg);
        }
        if JOB_BUSY.load(std::sync::atomic::Ordering::Acquire) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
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
            RichText::new(crate::i18n::translate_ui("Install Mod hashes the file (SHA-256) and scans it with Windows Defender first; a threat stops the install. New mods go into the open category."))
                .size(11.0)
                .color(pal.text_muted),
        );
        let mut tab = MOD_TAB.load(std::sync::atomic::Ordering::Relaxed).min(crate::modlib::CATEGORIES.len() - 1);
        console_subtabs(ui, pal, &crate::modlib::CATEGORIES, &mut tab);
        MOD_TAB.store(tab, std::sync::atomic::Ordering::Relaxed);

        ui.add_space(6.0);
        let mut query = MOD_SEARCH.lock().unwrap_or_else(|e| e.into_inner()).clone();
        ui.horizontal(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Search:")).size(11.5).color(pal.text_muted));
            let resp = ui.add(egui::TextEdit::singleline(&mut query).hint_text("Filter by name, folder, or category...").desired_width(240.0));
            if resp.changed() {
                *MOD_SEARCH.lock().unwrap_or_else(|e| e.into_inner()) = query.clone();
            }
            if !query.is_empty() && ui.add(soft_btn("Clear", pal)).clicked() {
                query.clear();
                *MOD_SEARCH.lock().unwrap_or_else(|e| e.into_inner()) = String::new();
            }
        });
        let q_low = query.trim().to_ascii_lowercase();

        ui.add_space(6.0);
        if external_mods.is_empty() {
            Frame::new()
                .fill(pal.card_alt.gamma_multiply(0.5))
                .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("No .dll or .asi mods found in {}\\ (mods\\, plugins\\, scripthook\\shvi\\plugins\\).", cfg.runtime_dir))
                            .size(12.0)
                            .color(pal.text_muted),
                    );
                });
        } else {
            let mut toggled: Option<ExternalMod> = None;
            let lib = crate::modlib::load(&cfg.runtime_dir);
            let busy = JOB_BUSY.load(std::sync::atomic::Ordering::Acquire);
            let purple = egui::Color32::from_rgb(0x8E, 0x5C, 0xD9);
            let mut shown = 0usize;
            for entry in external_mods.iter() {
                if crate::modcatalog::owned_in(&entry.folder, &entry.display_name) {
                    continue;
                }
                let cat = crate::modlib::category_of(&lib, &entry.display_name);
                if tab != 0 && crate::modlib::CATEGORIES[tab] != cat {
                    continue;
                }
                if !q_low.is_empty()
                    && !entry.display_name.to_ascii_lowercase().contains(&q_low)
                    && !entry.folder.to_ascii_lowercase().contains(&q_low)
                    && !cat.to_ascii_lowercase().contains(&q_low)
                {
                    continue;
                }
                shown += 1;
                let info = lib.mods.iter().find(|e| e.file.eq_ignore_ascii_case(&entry.display_name)).cloned();
                Frame::new()
                    .fill(pal.card_alt.gamma_multiply(0.42))
                    .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.35)))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            let mut checked = entry.enabled;
                            if ui.checkbox(&mut checked, RichText::new(&entry.display_name).strong()).changed() {
                                toggled = Some(entry.clone());
                            }
                            let short_dir = match entry.folder.as_str() {
                                "scripthook/shvi/plugins" => "shvi\\plugins\\",
                                "plugins" => "plugins\\",
                                _ => "mods\\",
                            };
                            ui.label(RichText::new(short_dir).size(10.5).color(pal.cyan));
                            ui.label(RichText::new(&cat).size(10.5).color(pal.text_muted));
                            if entry.size_bytes > 0 {
                                ui.label(RichText::new(crate::download::human_bytes(entry.size_bytes)).size(10.5).color(pal.text_muted));
                            }
                            let lib_status = crate::modlib::inspect_entry(&cfg.runtime_dir, &entry.path, info.as_ref());
                            if let Some(ref pe) = entry.pe_version {
                                ui.label(RichText::new(format!("v{pe}")).size(10.5).color(pal.text_muted));
                            } else if let Some(i) = &info
                                && !i.version.is_empty()
                            {
                                ui.label(RichText::new(format!("v{}", i.version)).size(10.5).color(pal.text_muted));
                            }
                            if let Some(ok) = lib_status.hash_verified {
                                let (htxt, hcol) = if ok {
                                    ("Verified".to_owned(), Color32::from_rgb(55, 214, 122))
                                } else {
                                    (crate::i18n::translate_ui("Modified on disk"), pal.peach)
                                };
                                ui.label(RichText::new(htxt).size(10.5).color(hcol));
                            }
                            if lib_status.total_extras > 0 {
                                let ecol = if lib_status.present_extras == lib_status.total_extras {
                                    pal.text_muted
                                } else {
                                    Color32::from_rgb(232, 178, 56)
                                };
                                ui.label(RichText::new(format!("+{}/{} files", lib_status.present_extras, lib_status.total_extras)).size(10.5).color(ecol));
                            }
                            if let Some(i) = &info
                                && !i.scan.is_empty()
                            {
                                ui.label(RichText::new(&i.scan).size(10.5).color(pal.text_muted));
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let btn = egui::Button::new(RichText::new(crate::i18n::translate_ui("Uninstall")).color(egui::Color32::WHITE)).fill(purple);
                                if ui.add_enabled(!busy, btn).clicked() {
                                    let (rt, file) = (cfg.runtime_dir.clone(), entry.display_name.clone());
                                    run_mod_job(move || crate::modlib::uninstall(&rt, &file));
                                }
                                if let Some(i) = info.filter(|i| !i.update_repo.trim().is_empty())
                                    && ui.add_enabled(!busy, soft_btn("Check for Updates", pal)).clicked()
                                {
                                    run_mod_job(move || crate::modlib::check_update(&i));
                                }
                            });
                        });
                    });
                ui.add_space(4.0);
            }
            if shown == 0 {
                ui.label(RichText::new(crate::i18n::translate_ui("No mods match this filter.")).size(11.5).color(pal.text_muted));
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

// --- Script Hooks & Mods (catalog) ---
/// The catalog's hooks and mods: install, on/off, uninstall, live tracking, and GitHub update checks.
fn draw_catalog(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &LauncherConfig,
    mod_updates: &Arc<Mutex<crate::modcatalog::ModUpdateState>>,
    live_watch: bool,
) {
    use crate::modcatalog::{
        CATALOG, ModIntegrity, State, blocked_by, inspect_all_cached, set_enabled,
        spawn_mod_online_check, state, uninstall,
    };
    use std::sync::atomic::Ordering;

    let inspections = inspect_all_cached(&cfg.runtime_dir, Some(ui.ctx()));
    let upd_snapshot = mod_updates.lock().unwrap_or_else(|e| e.into_inner()).clone();
    rounded_card(ui, pal, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Script Hooks & Mods")).size(14.5).strong().color(pal.pink));
            let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
            let dot_c = if live_watch { Color32::from_rgb(55, 214, 122) } else { pal.text_muted };
            ui.painter().circle_filled(dot_r.center(), 3.6, dot_c);
            let watch_lbl = if live_watch {
                crate::i18n::translate_ui("Live folder watch")
            } else {
                crate::i18n::translate_ui("Untracked")
            };
            ui.label(RichText::new(watch_lbl).size(11.0).color(if live_watch { pal.cyan } else { pal.text_muted }));
            if let Some(at) = upd_snapshot.last_checked_at {
                ui.label(
                    RichText::new(format!("· Last checked: {}", crate::file_track::human_age(at)))
                        .size(11.0)
                        .color(pal.text_muted),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let lbl = if upd_snapshot.checking {
                    crate::i18n::translate_ui("Checking Mods...")
                } else {
                    crate::i18n::translate_ui("Check Mod Updates")
                };
                if ui.add_enabled(!upd_snapshot.checking, soft_btn(&lbl, pal)).clicked() {
                    spawn_mod_online_check(cfg.runtime_dir.clone(), Arc::clone(mod_updates));
                }
            });
        });
        ui.label(
            RichText::new(crate::i18n::translate_ui("Each one is downloaded from its GitHub release, checked against the SHA-256 pinned here and scanned with Windows Defender. Off renames its files to .disabled. Close the game before changing them."))
                .size(11.0)
                .color(pal.text_muted),
        );
        if let Some(ref err) = upd_snapshot.error {
            ui.add_space(4.0);
            ui.label(RichText::new(err).size(11.0).color(pal.peach));
        }
        let busy = JOB_BUSY.load(Ordering::Acquire);
        if !upd_snapshot.notices.is_empty() {
            ui.add_space(6.0);
            Frame::new()
                .fill(pal.peach.gamma_multiply(0.12))
                .stroke(Stroke::new(1.0_f32, pal.peach.gamma_multiply(0.55)))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Mod Updates · {} available",
                                upd_snapshot.notices.len()
                            ))
                            .size(12.0)
                            .strong()
                            .color(pal.peach),
                        );
                        for n in &upd_snapshot.notices {
                            ui.label(
                                RichText::new(format!("· {} (v{} -> v{})", n.name, n.installed_ver, n.latest_ver))
                                    .size(11.0)
                                    .color(pal.text_muted),
                            );
                        }
                        if ui.add_enabled(!busy, crate::theme::primary_btn("Update All", pal)).clicked() {
                            let rt = cfg.runtime_dir.clone();
                            let notices = upd_snapshot.notices.clone();
                            let upd_arc = Arc::clone(mod_updates);
                            run_mod_job(move || {
                                let mut ok = 0usize;
                                let mut errs = Vec::new();
                                for n in notices {
                                    if let Some(cm) = crate::modcatalog::find(&n.id) {
                                        match crate::modcatalog::install_resolved(&rt, cm, Some(&n.resolved)) {
                                            Ok(_) => {
                                                ok += 1;
                                                upd_arc.lock().unwrap_or_else(|e| e.into_inner()).notices.retain(|x| x.id != n.id);
                                            }
                                            Err(e) => errs.push(e),
                                        }
                                    }
                                }
                                if errs.is_empty() {
                                    Ok(format!("Updated {ok} mod(s)."))
                                } else {
                                    Err(format!("Updated {ok} mod(s) · {}", errs[0]))
                                }
                            });
                        }
                    });
                });
        }
        ui.add_space(6.0);
        let warn = egui::Color32::from_rgb(0xE0, 0xA0, 0x40);
        for m in CATALOG {
            let insp = inspections.get(m.id);
            let st = insp.map_or_else(|| state(&cfg.runtime_dir, m), |i| i.state);
            let notice = upd_snapshot.notices.iter().find(|n| n.id == m.id);
            let blocked = blocked_by(&cfg.runtime_dir, m);
            Frame::new()
                .fill(pal.card_alt.gamma_multiply(0.5))
                .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let dim = blocked.is_some() && st != State::On;
                    ui.horizontal_wrapped(|ui| {
                        let title = RichText::new(m.name).size(13.0).strong();
                        ui.label(if dim { title.color(pal.text_muted) } else { title });
                        let ver_txt = match (st, insp.and_then(|i| i.installed_version.as_deref())) {
                            (State::Missing, _) => format!("v{}", m.version),
                            (_, Some(v)) => format!("v{v}"),
                            (_, None) => format!("v{} ({})", m.version, crate::i18n::translate_ui("Untracked")),
                        };
                        ui.label(RichText::new(ver_txt).size(11.0).color(pal.text_muted));
                        ui.label(RichText::new(format!("{} · {}", m.author, m.license)).size(11.0).color(pal.text_muted));
                        let (txt, col) = match st {
                            State::On => ("On", pal.cyan),
                            State::Off => ("Off", pal.text_muted),
                            State::Missing => ("Not installed", pal.text_muted),
                        };
                        ui.label(RichText::new(txt).size(11.0).color(col));
                        if let Some(i) = insp
                            && i.integrity != ModIntegrity::NotInstalled
                        {
                            let (itxt, icol) = match i.integrity {
                                ModIntegrity::Verified => ("Verified".to_owned(), Color32::from_rgb(55, 214, 122)),
                                ModIntegrity::ModifiedOnDisk => (crate::i18n::translate_ui("Modified on disk"), pal.peach),
                                ModIntegrity::Partial => (format!("Partial ({}/{})", i.present_owned, i.total_owned), warn),
                                ModIntegrity::NotInstalled => (String::new(), pal.text_muted),
                            };
                            ui.label(RichText::new(itxt).size(10.5).color(icol));
                            if i.total_owned > 0 && i.installed_bytes > 0 {
                                ui.label(
                                    RichText::new(format!(
                                        "{}/{} files · {}",
                                        i.present_owned,
                                        i.total_owned,
                                        crate::download::human_bytes(i.installed_bytes)
                                    ))
                                    .size(10.5)
                                    .color(pal.text_muted),
                                );
                            }
                        }
                        if let Some(n) = notice {
                            ui.label(
                                RichText::new(format!("v{} -> v{}", n.installed_ver, n.latest_ver))
                                    .size(10.5)
                                    .strong()
                                    .color(pal.peach),
                            );
                        }
                    });
                    ui.label(RichText::new(crate::i18n::translate_ui(m.about)).size(11.0).color(pal.text_muted));
                    if !m.note.is_empty() {
                        ui.label(RichText::new(crate::i18n::translate_ui(m.note)).size(9.5).color(pal.text_muted.gamma_multiply(0.85)));
                    }
                    if let Some(req) = blocked {
                        ui.label(
                            RichText::new(format!("Needs {}: install it and switch it on first.", req.name))
                                .size(11.0)
                                .color(warn),
                        );
                    }
                    ui.horizontal_wrapped(|ui| {
                        let rt = cfg.runtime_dir.clone();
                        match st {
                            State::Missing if m.url.is_some() => {
                                let btn = egui::Button::new(RichText::new(crate::i18n::translate_ui("Install")).color(egui::Color32::WHITE)).fill(pal.pink);
                                if ui.add_enabled(!busy && blocked.is_none(), btn).clicked() {
                                    let upd_arc = Arc::clone(mod_updates);
                                    run_mod_job(move || {
                                        let r = crate::modcatalog::install(&rt, m);
                                        if r.is_ok() {
                                            upd_arc.lock().unwrap_or_else(|e| e.into_inner()).notices.retain(|x| x.id != m.id);
                                        }
                                        r
                                    });
                                }
                            }
                            State::Missing => {}
                            State::On | State::Off => {
                                let mut on = st == State::On;
                                let can = !busy && (blocked.is_none() || on);
                                if ui.add_enabled(can, egui::Checkbox::new(&mut on, "On")).changed() {
                                    let rt = rt.clone();
                                    run_mod_job(move || set_enabled(&rt, m, on));
                                }
                                let upd_lbl = if notice.is_some() { "Update" } else { "Update" };
                                if ui.add_enabled(!busy, soft_btn(upd_lbl, pal)).clicked() {
                                    let rt = rt.clone();
                                    let res_opt = notice.map(|n| n.resolved.clone());
                                    let upd_arc = Arc::clone(mod_updates);
                                    run_mod_job(move || {
                                        let r = crate::modcatalog::install_resolved(&rt, m, res_opt.as_ref());
                                        if r.is_ok() {
                                            upd_arc.lock().unwrap_or_else(|e| e.into_inner()).notices.retain(|x| x.id != m.id);
                                        }
                                        r
                                    });
                                }
                                if ui.add_enabled(!busy, soft_btn("Uninstall", pal)).clicked() {
                                    let upd_arc = Arc::clone(mod_updates);
                                    run_mod_job(move || {
                                        let r = uninstall(&rt, m);
                                        if r.is_ok() {
                                            upd_arc.lock().unwrap_or_else(|e| e.into_inner()).notices.retain(|x| x.id != m.id);
                                        }
                                        r
                                    });
                                }
                            }
                        }
                        if ui.add(soft_btn("Open Page", pal)).clicked() {
                            crate::updater::open_url(m.page);
                        }
                    });
                });
            ui.add_space(4.0);
        }
    });
}
