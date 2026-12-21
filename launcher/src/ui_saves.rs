use std::path::Path;

use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, RichText, Sense,
    Stroke, TextureHandle, Ui, Vec2,
};

use crate::config::LauncherConfig;
use crate::runner::{open_folder, runtime_exe_path};
use crate::saves::{
    CarriedItem, LEONIDA_SPOTS, SaveEditorDraft, SaveExportFormat, SaveInventory, archive_and_delete_slot,
    backup_all_saves, backup_single_slot, export_slot_as, import_external_save, restore_backup,
};
use crate::theme::{Palette, helper_text, primary_btn, rounded_card, section_header, soft_btn};

/// Shown while the game runs: it writes these folders itself, so changing
/// them under it could lose or corrupt an autosave.
const GAME_RUNNING_NOTE: &str =
    "The game is running. Restore, Archive & Remove and Apply Changes are available again after you quit it.";

const CRIM_GLOW_COLORS: [Color32; 5] = [
    Color32::from_rgb(247, 227, 168),
    Color32::from_rgb(245, 186, 140),
    Color32::from_rgb(176, 98, 234),
    Color32::from_rgb(230, 72, 85),
    Color32::from_rgb(143, 153, 171),
];

const LOVE_GLOW_COLORS: [Color32; 4] = [
    Color32::from_rgb(155, 102, 212),
    Color32::from_rgb(213, 120, 222),
    Color32::from_rgb(255, 76, 152),
    Color32::from_rgb(255, 122, 61),
];

// --- Save Manager & Editor ---
/// The save list, the save editor and the backups.
pub fn draw_saves_panel(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &LauncherConfig,
    save_inv: &SaveInventory,
    selected_save_idx: &mut Option<usize>,
    save_draft: &mut SaveEditorDraft,
    crim_tex: &[TextureHandle],
    love_tex: &[TextureHandle],
    req_inspect: &mut bool,
    req_apply: &mut bool,
    req_refresh: &mut bool,
    toast_out: &mut Option<String>,
    game_running: bool,
) {
    if game_running {
        helper_text(ui, pal, GAME_RUNNING_NOTE);
        ui.add_space(6.0);
    }
    if let Some(sel_idx) = *selected_save_idx
        && let Some(slot) = save_inv.slots.get(sel_idx)
        && save_draft.loaded_for_dir.as_ref() != Some(&slot.container_dir)
        && !save_draft.loading
    {
        *req_inspect = true;
    }

    rounded_card(ui, pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Your Saves")).size(14.5).strong().color(pal.pink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(soft_btn("Open Saves Folder", pal)).clicked() {
                    let target = save_inv
                        .active_saves_dir
                        .as_deref()
                        .unwrap_or_else(|| Path::new(&cfg.data_root));
                    open_folder(target);
                }
                if ui.add_enabled(save_inv.active_saves_dir.is_some(), primary_btn("Backup All Saves", pal)).clicked() {
                    match backup_all_saves(save_inv) {
                        Ok(dest) => {
                            *req_refresh = true;
                            *toast_out = Some(format!(
                                "Backed up all saves to {}",
                                dest.file_name().unwrap_or_default().to_string_lossy()
                            ));
                        }
                        Err(e) => *toast_out = Some(e),
                    }
                }
                if ui.add(soft_btn("Refresh", pal)).clicked() {
                    *req_refresh = true;
                }
            });
        });
        ui.add_space(4.0);
        if let Some(dir) = &save_inv.active_saves_dir {
            helper_text(
                ui,
                pal,
                &format!(
                    "Source: {}  ·  {} story save(s), {} profile container(s).",
                    dir.display(),
                    save_inv.slots.len(),
                    save_inv.profile_containers
                ),
            );
        } else {
            helper_text(ui, pal, &format!("No save containers found in {}.", cfg.data_root));
        }

        ui.add_space(6.0);
        if save_inv.slots.is_empty() {
            ui.label(RichText::new(crate::i18n::translate_ui("No story saves found yet. Play until the game saves once.")).size(13.0).color(pal.text_muted));
        } else {
            egui::ScrollArea::vertical()
                .id_salt("saves_slot_list")
                .max_height(210.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (idx, slot) in save_inv.slots.iter().enumerate() {
                        let selected = *selected_save_idx == Some(idx);
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), Sense::click());
                        let bg = if selected {
                            pal.pink_deep.gamma_multiply(if pal.dark { 0.32 } else { 0.16 })
                        } else if resp.hovered() {
                            pal.card_alt.gamma_multiply(0.95)
                        } else {
                            pal.card_alt.gamma_multiply(0.65)
                        };
                        ui.painter().rect(
                            rect,
                            CornerRadius::same(7),
                            bg,
                            Stroke::new(if selected { 1.6_f32 } else { 1.0_f32 }, if selected { pal.pink } else { pal.border.gamma_multiply(0.5) }),
                            egui::StrokeKind::Inside,
                        );
                        let lx = rect.left() + 14.0;
                        ui.painter().text(Pos2::new(lx, rect.top() + 14.0), egui::Align2::LEFT_TOP, &slot.mission_name, FontId::proportional(14.5), pal.text);
                        let badge = if slot.is_autosave { "AUTOSAVE" } else { "MANUAL" };
                        ui.painter().text(Pos2::new(rect.right() - 14.0, rect.top() + 14.0), egui::Align2::RIGHT_TOP, badge, FontId::proportional(10.5), if slot.is_autosave { pal.peach } else { pal.cyan });
                        ui.painter().text(
                            Pos2::new(lx, rect.top() + 34.0),
                            egui::Align2::LEFT_TOP,
                            format!("{} · v{} · {:.0} KB · {}", slot.slot_id, slot.version_num, slot.size_kb(), slot.display_date()),
                            FontId::proportional(11.0),
                            pal.text_muted,
                        );
                        ui.painter().text(
                            Pos2::new(rect.right() - 14.0, rect.bottom() - 12.0),
                            egui::Align2::RIGHT_BOTTOM,
                            format!("{:.2}%", slot.progress_pct),
                            FontId::proportional(11.5),
                            pal.peach,
                        );
                        if resp.clicked() {
                            *selected_save_idx = Some(idx);
                        }
                        ui.add_space(5.0);
                    }
                });
        }
    });

    if let Some(sel_idx) = *selected_save_idx
        && let Some(slot) = save_inv.slots.get(sel_idx).cloned()
    {
        ui.add_space(12.0);
        rounded_card(ui, pal, |ui| {
            ui.label(
                RichText::new(format!("Save Editor · {} ({:.2}%)", slot.mission_name, slot.progress_pct))
                    .size(14.5)
                    .strong()
                    .color(pal.pink),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add(soft_btn("Backup Slot", pal)).clicked() {
                    match backup_single_slot(save_inv, &slot) {
                        Ok(dest) => *toast_out = Some(format!("Saved slot snapshot to {}", dest.file_name().unwrap_or_default().to_string_lossy())),
                        Err(e) => *toast_out = Some(e),
                    }
                }
                if ui.add(soft_btn("Open Slot Folder", pal)).clicked() {
                    open_folder(&slot.container_dir);
                }
                if ui.add(soft_btn("Open Save Data Folder", pal)).clicked() {
                    open_folder(Path::new(&cfg.data_root));
                }
                if ui
                    .add_enabled(!game_running, soft_btn("Archive & Remove", pal))
                    .on_disabled_hover_text(GAME_RUNNING_NOTE)
                    .clicked()
                {
                    match archive_and_delete_slot(save_inv, &slot) {
                        Ok(arch) => {
                            *req_refresh = true;
                            *toast_out = Some(format!("Archived {} to {}", slot.slot_id, arch.file_name().unwrap_or_default().to_string_lossy()));
                        }
                        Err(e) => *toast_out = Some(e),
                    }
                }
                if ui.add(soft_btn("Export for PS5", pal)).clicked() {
                    if let Some(dest) = rfd::FileDialog::new()
                        .set_title("Export Save for PS5 (ASAV v1)")
                        .set_file_name(if slot.is_autosave { "memory.dat".to_owned() } else { format!("{}_ps5.bin", slot.slot_id) })
                        .save_file()
                    {
                        let rt = runtime_exe_path(cfg);
                        match export_slot_as(&rt, Path::new(&cfg.game_exe), &slot, SaveExportFormat::Ps5, &dest) {
                            Ok(m) | Err(m) => *toast_out = Some(m),
                        }
                    }
                }
                if ui.add(soft_btn("Export for Xbox (.zip)", pal)).clicked() {
                    if let Some(dest) = rfd::FileDialog::new()
                        .set_title("Export Save for Xbox Connected Storage (.zip)")
                        .add_filter("ZIP archive", &["zip"])
                        .set_file_name(format!("{}_xbox.zip", slot.slot_id))
                        .save_file()
                    {
                        let rt = runtime_exe_path(cfg);
                        match export_slot_as(&rt, Path::new(&cfg.game_exe), &slot, SaveExportFormat::Xbox, &dest) {
                            Ok(m) | Err(m) => *toast_out = Some(m),
                        }
                    }
                }
                if ui.add(soft_btn("Export PC Zip", pal)).clicked() {
                    if let Some(dest) = rfd::FileDialog::new()
                        .set_title("Export Portable MiamiVice Save (.zip)")
                        .add_filter("ZIP archive", &["zip"])
                        .set_file_name(format!("{}_miamivice.zip", slot.slot_id))
                        .save_file()
                    {
                        let rt = runtime_exe_path(cfg);
                        match export_slot_as(&rt, Path::new(&cfg.game_exe), &slot, SaveExportFormat::PortableZip, &dest) {
                            Ok(m) | Err(m) => *toast_out = Some(m),
                        }
                    }
                }
            });

            ui.add_space(6.0);
            let status_txt = if save_draft.loading {
                "Reading the save...".to_owned()
            } else if let Some(ref err) = save_draft.error_message {
                format!("This save could not be read fully: {err}")
            } else if save_draft.stats_loaded {
                format!(
                    "Ready to edit · save checks: {} · player at ({:.0}, {:.0}, {:.0})",
                    if save_draft.mac_valid && save_draft.header_joaat_valid { "OK" } else { "one does not match, the save may be damaged" },
                    save_draft.pos_x, save_draft.pos_y, save_draft.pos_z
                )
            } else {
                save_draft.status_message.clone()
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(status_txt).size(12.0).color(if save_draft.error_message.is_some() { pal.coral } else { pal.cyan }));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(!save_draft.loading, soft_btn("Reload Save Values", pal)).clicked() {
                        save_draft.loaded_for_dir = None;
                        *req_inspect = true;
                    }
                });
            });
            ui.add_space(8.0);

            ui.add_enabled_ui(!save_draft.loading, |ui| {
                ui.columns(2, |cols| {
                    Frame::new()
                        .fill(pal.card_alt.gamma_multiply(0.55))
                        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(12))
                        .show(&mut cols[0], |ui| {
                            ui.label(RichText::new(crate::i18n::translate_ui("Finances, Criminal Status & Love Meter")).size(13.0).strong().color(pal.cyan));
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(crate::i18n::translate_ui("Cash #1 ($)")).color(pal.text_muted));
                                ui.add(egui::DragValue::new(&mut save_draft.account0_dollars).range(0.0..=999_999_999.0).speed(250.0).max_decimals(2).prefix("$"));
                                ui.add_space(8.0);
                                ui.label(RichText::new(crate::i18n::translate_ui("Cash #2 ($)")).color(pal.text_muted));
                                ui.add(egui::DragValue::new(&mut save_draft.account1_dollars).range(0.0..=999_999_999.0).speed(250.0).max_decimals(2).prefix("$"));
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if ui.add(soft_btn("+$100K Both", pal)).clicked() {
                                    save_draft.account0_dollars = (save_draft.account0_dollars + 100_000.0).min(999_999_999.0);
                                    save_draft.account1_dollars = (save_draft.account1_dollars + 100_000.0).min(999_999_999.0);
                                }
                                if ui.add(soft_btn("Max Cash ($10M)", pal)).clicked() {
                                    save_draft.account0_dollars = 10_000_000.0;
                                    save_draft.account1_dollars = 10_000_000.0;
                                }
                            });

                            ui.add_space(10.0);
                            ui.label(RichText::new(crate::i18n::translate_ui("Criminal Status")).size(12.0).strong().color(pal.text));
                            ui.add_space(4.0);
                            let crim_vals: [(&str, i64); 5] = [
                                ("Professional", 0),
                                ("Hardened", 50),
                                ("Violent", 100),
                                ("Psycho", 175),
                                ("Irredeemable", 250),
                            ];
                            let active_crim = crim_vals
                                .iter()
                                .enumerate()
                                .min_by_key(|(_, (_, v))| (save_draft.criminal_status_raw - *v).abs())
                                .map(|(i, _)| i)
                                .unwrap_or(0);
                            if let Some(chosen) = draw_glow_icon_row(
                                ui,
                                "crim_icon_list",
                                crim_tex,
                                &CRIM_GLOW_COLORS,
                                &crim_vals.iter().map(|(l, _)| *l).collect::<Vec<_>>(),
                                active_crim,
                                pal,
                            ) {
                                save_draft.criminal_status_raw = crim_vals[chosen].1;
                            }

                            ui.add_space(10.0);
                            ui.label(RichText::new(crate::i18n::translate_ui("Love Meter")).size(12.0).strong().color(pal.text));
                            ui.add_space(4.0);
                            let rel_vals: [(&str, i64, &str); 4] = [
                                (
                                    "Running on Empty",
                                    -100,
                                    "1/4 · Gray broken heart: connection is strained and nearly depleted.",
                                ),
                                (
                                    "Partners in Crime",
                                    -25,
                                    "2/4 · Pink & gray broken heart: romance is fading; they behave more like platonic crime partners than lovers.",
                                ),
                                (
                                    "Crazy in Love",
                                    50,
                                    "3/4 · Pink heart: firmly in love and warmly affectionate toward each other.",
                                ),
                                (
                                    "Hot Together",
                                    100,
                                    "4/4 · Burning heart: madly in love; constantly affectionate with kisses, hugs, and compliments. Settles back toward level 3 over time without maintenance.",
                                ),
                            ];
                            let active_love = rel_vals
                                .iter()
                                .enumerate()
                                .min_by_key(|(_, (_, v, _))| (save_draft.relationship_raw - *v).abs())
                                .map(|(i, _)| i)
                                .unwrap_or(0);
                            if let Some(chosen) = draw_glow_icon_row(
                                ui,
                                "love_icon_list",
                                love_tex,
                                &LOVE_GLOW_COLORS,
                                &rel_vals.iter().map(|(l, _, _)| *l).collect::<Vec<_>>(),
                                active_love,
                                pal,
                            ) {
                                save_draft.relationship_raw = rel_vals[chosen].1;
                            }
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(rel_vals[active_love].2)
                                        .size(11.0)
                                        .color(pal.text_muted),
                                )
                                .wrap(),
                            );
                        });

                    Frame::new()
                        .fill(pal.card_alt.gamma_multiply(0.55))
                        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(12))
                        .show(&mut cols[1], |ui| {
                            ui.label(RichText::new(crate::i18n::translate_ui("Characters, World Clock & Outfits")).size(13.0).strong().color(pal.peach));
                            ui.add_space(6.0);
                            egui::Grid::new("save_edit_right").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                                ui.label(RichText::new(crate::i18n::translate_ui("Player Health")).color(pal.text_muted));
                                ui.add(egui::Slider::new(&mut save_draft.health, 1.0..=250.0).max_decimals(1));
                                ui.end_row();
                                ui.label(RichText::new(crate::i18n::translate_ui("Lucia Meter")).color(pal.text_muted));
                                ui.add(egui::Slider::new(&mut save_draft.lucia_meter, -100.0..=100.0).max_decimals(1));
                                ui.end_row();
                                ui.label(RichText::new(crate::i18n::translate_ui("Jason Meter")).color(pal.text_muted));
                                ui.add(egui::Slider::new(&mut save_draft.jason_meter, -100.0..=100.0).max_decimals(1));
                                ui.end_row();
                                ui.label(RichText::new(crate::i18n::translate_ui("Relationship value")).color(pal.text_muted));
                                ui.add(egui::Slider::new(&mut save_draft.relationship_raw, -100..=100));
                                ui.end_row();
                                ui.label(RichText::new(crate::i18n::translate_ui("In-Game Clock")).color(pal.text_muted));
                                ui.horizontal(|ui| {
                                    ui.add(egui::DragValue::new(&mut save_draft.clock_hour).range(0..=23).suffix("h"));
                                    ui.add(egui::DragValue::new(&mut save_draft.clock_min).range(0..=59).suffix("m"));
                                    ui.add(egui::DragValue::new(&mut save_draft.clock_day).range(0..=9999).prefix("Day "));
                                });
                                ui.end_row();
                                ui.label(RichText::new(crate::i18n::translate_ui("Time Presets")).color(pal.text_muted));
                                ui.horizontal_wrapped(|ui| {
                                    for (lbl, h, m) in [("Dawn", 6, 0), ("Noon", 12, 0), ("Sunset", 18, 30), ("Night", 0, 0)] {
                                        if ui.add(soft_btn(lbl, pal)).clicked() {
                                            save_draft.clock_hour = h;
                                            save_draft.clock_min = m;
                                        }
                                    }
                                });
                                ui.end_row();
                                if !save_draft.game_date.is_empty() {
                                    ui.label(RichText::new(crate::i18n::translate_ui("Game Date")).color(pal.text_muted));
                                    ui.label(RichText::new(&save_draft.game_date).color(pal.text));
                                    ui.end_row();
                                }
                            });
                            ui.add_space(6.0);
                            ui.checkbox(
                                &mut save_draft.unlock_outfits,
                                format!("Unlock Secret Outfits ({}/{} unlocked)", save_draft.outfits_unlocked, save_draft.outfits_total),
                            );
                            ui.checkbox(&mut save_draft.max_lucia_jason_attrs, crate::i18n::translate_ui("Max Lucia & Jason Skills (99) + Special Meter"));
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if ui.add(soft_btn("Unlock & Max All", pal)).clicked() {
                                    save_draft.unlock_outfits = true;
                                    save_draft.max_lucia_jason_attrs = true;
                                    save_draft.health = 250.0;
                                    save_draft.full_armour = true;
                                    save_draft.refill_ammo = true;
                                    save_draft.max_consumables = true;
                                    save_draft.relationship_raw = 100;
                                    save_draft.lucia_meter = 100.0;
                                    save_draft.jason_meter = 100.0;
                                }
                                if ui.add(soft_btn("Revert", pal)).clicked() {
                                    save_draft.loaded_for_dir = None;
                                    *req_inspect = true;
                                }
                            });
                        });
                });

                draw_save_extras(ui, pal, save_draft);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(crate::i18n::translate_ui("Backs this save up first, then writes your changes and updates its checks so the game accepts it."))
                            .size(11.5)
                            .color(pal.text_muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let can_apply = save_draft.stats_loaded && !save_draft.loading && !game_running;
                        let lbl = if save_draft.loading { "Applying..." } else { "Apply Changes to Save" };
                        if ui.add_enabled(can_apply, primary_btn(lbl, pal).min_size(Vec2::new(186.0, 30.0))).clicked() {
                            *req_apply = true;
                        }
                    });
                });
            });
        });
    }

    ui.add_space(12.0);
    draw_cross_platform_converter(ui, pal, cfg, save_inv, req_refresh, toast_out, game_running);

    ui.add_space(12.0);
    rounded_card(ui, pal, |ui| {
        section_header(ui, pal, "Save Backups & Restore");
        if save_inv.backups.is_empty() {
            helper_text(ui, pal, "No backups yet. Use Backup All Saves before you edit a save.");
        } else {
            for bkp in &save_inv.backups {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&bkp.name).strong().color(pal.text));
                    ui.label(RichText::new(format!("{} slot(s) · {} ({:.2}%)", bkp.slot_count, bkp.latest_mission, bkp.latest_pct)).size(11.5).color(pal.text_muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(soft_btn("Open", pal)).clicked() {
                            open_folder(&bkp.path);
                        }
                        if ui
                            .add_enabled(!game_running, soft_btn("Restore", pal))
                            .on_disabled_hover_text(GAME_RUNNING_NOTE)
                            .clicked()
                        {
                            match restore_backup(save_inv, bkp) {
                                Ok(msg) => {
                                    *req_refresh = true;
                                    *toast_out = Some(msg);
                                }
                                Err(e) => *toast_out = Some(e),
                            }
                        }
                    });
                });
                ui.add_space(4.0);
            }
        }
    });

    ui.add_space(12.0);
    draw_xbox_cloud(ui, pal, cfg, save_inv, req_refresh, toast_out, game_running);
}

/// The Xbox Save Transfer download is running; its result, for the notification.
static XST_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static XST_RESULT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

// --- Xbox Cloud Saves ---
/// Xbox cloud saves through Xbox-Save-Transfer: install, start, and saves both ways.
fn draw_xbox_cloud(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &LauncherConfig,
    save_inv: &SaveInventory,
    req_refresh: &mut bool,
    toast_out: &mut Option<String>,
    game_running: bool,
) {
    use crate::xboxsaves as xst;
    use std::sync::atomic::Ordering;

    if let Some(msg) = XST_RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() {
        *toast_out = Some(msg);
    }
    let busy = XST_BUSY.load(Ordering::Acquire);
    if busy {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
    }
    let rt = cfg.runtime_dir.clone();
    let installed = xst::installed(&rt);
    let data = xst::data_dir(&rt);
    let download = xst::newest_download(&data);
    let provider = save_inv.active_saves_dir.as_deref().and_then(xst::provider_dir).unwrap_or_else(|| {
        Path::new(&cfg.data_root)
            .join("7952987A")
            .join("saves")
            .join("0009000000000001")
            .join("00000000-0000-0000-0000-00007952987a")
    });

    rounded_card(ui, pal, |ui| {
        section_header(ui, pal, "Xbox Cloud Saves (experimental)");
        helper_text(
            ui,
            pal,
            "Moves saves between your Xbox account's cloud and this PC with LotteWS's Xbox Save Transfer (GPL-3.0). It signs in through the Xbox app on this PC, reads and writes only GTA VI's cloud saves, and keeps a copy of each download. Local saves are already in the Xbox format, so they are copied as they are.",
        );
        helper_text(
            ui,
            pal,
            "1. Sign in to the Xbox app with the account you play on; on the console, save, quit GTA VI and let it sync.  2. Open Xbox Save Transfer and use Download cloud saves.  3. Import Newest Download (your saves are backed up first).  To send saves back: Copy Local Saves to Download, then Refresh local files and upload in Xbox Save Transfer. Uploading closes GTA VI on the console.",
        );
        ui.add_space(4.0);
        let status = match (&download, installed) {
            (_, false) => "Xbox Save Transfer is not installed.".to_owned(),
            (Some(d), true) => format!("Newest download: {}", d.display()),
            (None, true) => "No cloud download yet.".to_owned(),
        };
        ui.label(RichText::new(status).size(11.5).color(pal.text_muted));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if !installed {
                if ui.add_enabled(!busy, primary_btn(if busy { "Downloading..." } else { "Install Xbox Save Transfer" }, pal)).clicked()
                    && !XST_BUSY.swap(true, Ordering::AcqRel)
                {
                    let rt = rt.clone();
                    std::thread::spawn(move || {
                        let msg = match xst::install(&rt) {
                            Ok(m) | Err(m) => m,
                        };
                        *XST_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
                        XST_BUSY.store(false, Ordering::Release);
                    });
                }
            } else if ui.add(primary_btn("Open Xbox Save Transfer", pal)).clicked() {
                *toast_out = Some(match xst::start(&rt) {
                    Ok(m) | Err(m) => m,
                });
            }
            let can_import = download.is_some() && !game_running;
            if ui
                .add_enabled(can_import, soft_btn("Import Newest Download", pal))
                .on_disabled_hover_text(if game_running { GAME_RUNNING_NOTE } else { "Download cloud saves in Xbox Save Transfer first." })
                .clicked()
                && let Some(d) = &download
            {
                let backed = if save_inv.active_saves_dir.is_some() {
                    backup_all_saves(save_inv).map(|p| format!(" Your saves were backed up first to {}.", p.file_name().unwrap_or_default().to_string_lossy()))
                } else {
                    Ok(String::new())
                };
                *toast_out = Some(match backed.and_then(|b| xst::import_download(d, &provider).map(|n| (n, b))) {
                    Ok((n, b)) => format!("{n} save container(s) imported from the Xbox cloud download.{b}"),
                    Err(e) => e,
                });
                *req_refresh = true;
            }
            if ui
                .add_enabled(download.is_some() && !game_running, soft_btn("Copy Local Saves to Download", pal))
                .clicked()
                && let Some(d) = &download
            {
                *toast_out = Some(match xst::export_to_download(d, &provider) {
                    Ok(n) => format!("{n} file(s) copied into the download's editable files. In Xbox Save Transfer: Refresh local files, then Preview and upload."),
                    Err(e) => e,
                });
            }
            if let Some(d) = &download
                && ui.add(soft_btn("Open Download Folder", pal)).clicked()
            {
                open_folder(d);
            }
            if ui.add(soft_btn("Open Page", pal)).clicked() {
                crate::updater::open_url(xst::PAGE);
            }
        });
    });
}

/// Renders transparent icon items with zero borders/boxes and a layered colored radial outer glow.
fn draw_glow_icon_row(
    ui: &mut Ui,
    id_salt: &str,
    textures: &[TextureHandle],
    glow_colors: &[Color32],
    labels: &[&str],
    selected_idx: usize,
    pal: &Palette,
) -> Option<usize> {
    let mut picked = None;
    let slot_w = if !textures.is_empty() {
        ((ui.available_width() - 4.0 * (textures.len().saturating_sub(1) as f32)) / textures.len() as f32)
            .clamp(52.0, 84.0)
    } else {
        72.0
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 6.0);
        for (i, tex) in textures.iter().enumerate() {
            let (slot_r, resp) = ui.allocate_exact_size(Vec2::new(slot_w, 72.0), Sense::click());
            let icon_c = Pos2::new(slot_r.center().x, slot_r.top() + 24.0);
            let sel = i == selected_idx;
            let g_col = glow_colors.get(i).copied().unwrap_or(pal.pink);

            if sel {
                for (rad, alpha) in [(27.0, 20), (24.0, 34), (21.0, 52), (18.0, 74), (15.0, 96)] {
                    ui.painter().circle_filled(
                        icon_c,
                        rad,
                        Color32::from_rgba_unmultiplied(g_col.r(), g_col.g(), g_col.b(), alpha),
                    );
                }
            } else if resp.hovered() {
                ui.painter().circle_filled(
                    icon_c,
                    22.0,
                    Color32::from_rgba_unmultiplied(g_col.r(), g_col.g(), g_col.b(), 32),
                );
            }

            let draw_sz = if sel { Vec2::splat(42.0) } else { Vec2::splat(36.0) };
            let img_r = Rect::from_center_size(icon_c, draw_sz);
            let tint = if sel || resp.hovered() {
                Color32::WHITE
            } else {
                Color32::from_rgba_unmultiplied(235, 235, 242, 205)
            };
            ui.painter().image(
                tex.id(),
                img_r,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                tint,
            );
            let lbl = labels.get(i).copied().unwrap_or("");
            let galley = ui.painter().layout(
                lbl.to_owned(),
                FontId::proportional(9.5),
                if sel { g_col } else { pal.text_muted },
                slot_w + 4.0,
            );
            let tx = slot_r.center().x - galley.size().x * 0.5;
            ui.painter().galley(Pos2::new(tx, slot_r.top() + 49.0), galley, Color32::WHITE);
            if resp.clicked() {
                picked = Some(i);
            }
            let _ = ui.id().with((id_salt, i));
        }
    });
    picked
}

// --- Save Editor ---

fn extras_frame(pal: &Palette) -> Frame {
    Frame::new()
        .fill(pal.card_alt.gamma_multiply(0.55))
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::same(12))
}

fn muted_note(ui: &mut Ui, pal: &Palette, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(11.0).color(pal.text_muted)).wrap());
}

/// The items a character carries: who, what, how many of the most.
fn carried_list(ui: &mut Ui, pal: &Palette, id: &str, rows: &[CarriedItem], empty: &str) {
    if rows.is_empty() {
        muted_note(ui, pal, empty);
        return;
    }
    egui::ScrollArea::vertical().id_salt(id).max_height(120.0).show(ui, |ui| {
        egui::Grid::new(format!("{id}_grid")).num_columns(3).spacing([12.0, 4.0]).show(ui, |ui| {
            for r in rows {
                ui.label(RichText::new(&r.who).size(11.5).color(pal.text_muted));
                ui.label(RichText::new(&r.label).size(11.5).color(pal.text));
                let col = if r.qty < r.most { pal.peach } else { pal.cyan };
                ui.label(RichText::new(format!("{} / {}", r.qty, r.most)).size(11.5).color(col));
                ui.end_row();
            }
        });
    });
}

/// `URDL` as `U R D L`.
fn spaced(buttons: &str) -> String {
    buttons.chars().map(String::from).collect::<Vec<_>>().join(" ")
}

/// Cross-platform PS5 / Xbox / PC save converter & importer card.
fn draw_cross_platform_converter(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &LauncherConfig,
    save_inv: &SaveInventory,
    req_refresh: &mut bool,
    toast_out: &mut Option<String>,
    game_running: bool,
) {
    let slot_id_key = egui::Id::new("mivc_import_target_slot");
    let mut target_idx: usize = ui.data_mut(|d| d.get_temp(slot_id_key).unwrap_or(0));
    let slots = [
        "SARC0000", "SARC0001", "SARC0002", "SARC0003", "SARC0004",
        "SARC0005", "SARC0006", "SARC0007", "SARC0008", "SARC0015",
    ];
    target_idx = target_idx.min(slots.len() - 1);

    rounded_card(ui, pal, |ui| {
        section_header(ui, pal, "Cross-Platform Save Converter (PS5 / Xbox / PC)");
        helper_text(
            ui,
            pal,
            "Convert story saves from PS5 (ASAV v1, memory.dat, GarlicSaves chives.dat), Xbox Series, or Whiplash/PC (.zip or folder) directly into your MiamiVice save slots — or export your PC slots above back out for PS5 or Xbox.",
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Target Slot:")).size(12.0).color(pal.text_muted));
            let label = if slots[target_idx] == "SARC0015" {
                "SARC0015 (Autosave)".to_owned()
            } else {
                slots[target_idx].to_owned()
            };
            egui::ComboBox::from_id_salt("save_conv_slot_combo")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    for (i, s) in slots.iter().enumerate() {
                        let txt = if *s == "SARC0015" { "SARC0015 (Autosave)" } else { *s };
                        ui.selectable_value(&mut target_idx, i, txt);
                    }
                });
            ui.data_mut(|d| d.insert_temp(slot_id_key, target_idx));

            let rt = runtime_exe_path(cfg);
            let game_exe = Path::new(&cfg.game_exe);
            let can_import = !game_running && rt.is_file() && game_exe.is_file();
            let disabled_reason = if game_running {
                GAME_RUNNING_NOTE
            } else {
                "Select a valid game folder and ensure MiamiViceRuntime.exe is present first."
            };
            if ui
                .add_enabled(can_import, primary_btn("Import Save File / Zip...", pal))
                .on_disabled_hover_text(disabled_reason)
                .clicked()
                && let Some(src) = rfd::FileDialog::new()
                    .set_title("Select PS5, Xbox, GarlicSaves, or PC Save File (.zip / .dat / 0)")
                    .pick_file()
            {
                match import_external_save(&rt, game_exe, save_inv, &cfg.data_root, &src, slots[target_idx]) {
                    Ok(msg) | Err(msg) => {
                        *req_refresh = true;
                        *toast_out = Some(msg);
                    }
                }
            }
            if ui
                .add_enabled(can_import, soft_btn("Import Save Folder...", pal))
                .on_disabled_hover_text(disabled_reason)
                .clicked()
                && let Some(dir) = rfd::FileDialog::new()
                    .set_title("Select PS5 / Xbox / Whiplash Save Folder")
                    .pick_folder()
            {
                match import_external_save(&rt, game_exe, save_inv, &cfg.data_root, &dir, slots[target_idx]) {
                    Ok(msg) | Err(msg) => {
                        *req_refresh = true;
                        *toast_out = Some(msg);
                    }
                }
            }
        });
    });
}

/// Armour, ammo, consumables, world/teleport, map fog, garage & cheats.
fn draw_save_extras(ui: &mut Ui, pal: &Palette, d: &mut SaveEditorDraft) {
    ui.add_space(10.0);
    extras_frame(pal).show(ui, |ui| {
        ui.label(RichText::new(crate::i18n::translate_ui("World Teleport, Leonida Map Reveal & Garage")).size(13.0).strong().color(pal.pink));
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                ui.checkbox(&mut d.teleport_enabled, crate::i18n::translate_ui("Teleport Player Spawn & Ped Coordinates"));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(crate::i18n::translate_ui("X")).color(pal.text_muted));
                    ui.add(egui::DragValue::new(&mut d.pos_x).range(-15000.0..=15000.0).speed(1.0).max_decimals(2));
                    ui.label(RichText::new(crate::i18n::translate_ui("Y")).color(pal.text_muted));
                    ui.add(egui::DragValue::new(&mut d.pos_y).range(-15000.0..=15000.0).speed(1.0).max_decimals(2));
                    ui.label(RichText::new(crate::i18n::translate_ui("Z")).color(pal.text_muted));
                    ui.add(egui::DragValue::new(&mut d.pos_z).range(-200.0..=2500.0).speed(0.5).max_decimals(2));
                });
                ui.add_space(4.0);
                egui::ComboBox::from_id_salt("leonida_spot_combo")
                    .selected_text("Jump to Leonida Spot...")
                    .show_ui(ui, |ui| {
                        for (name, x, y, z) in LEONIDA_SPOTS {
                            if ui.selectable_label(false, name).clicked() {
                                d.pos_x = x;
                                d.pos_y = y;
                                d.pos_z = z;
                                d.teleport_enabled = true;
                            }
                        }
                    });
            });
            cols[1].vertical(|ui| {
                let total = d.map_regions_total.max(1);
                ui.label(
                    RichText::new(format!("Leonida Map Regions: {} / {total} uncovered", d.map_regions_found))
                        .size(12.0)
                        .color(pal.text),
                );
                ui.checkbox(&mut d.reveal_map, crate::i18n::translate_ui("Reveal Full Leonida Map (Clear Fog of War)"));
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("Garage & Parked Vehicles: {} container row(s)", d.vehicles_count))
                        .size(12.0)
                        .color(pal.text),
                );
                if d.tracker_removal_unlocked {
                    muted_note(ui, pal, "Mod Shop advanced tracker removal is already unlocked.");
                } else {
                    ui.checkbox(&mut d.unlock_tracker_removal, crate::i18n::translate_ui("Unlock Early Mod Shop Tracker Removal"));
                }
            });
        });
    });

    ui.add_space(10.0);
    ui.columns(2, |cols| {
        extras_frame(pal).show(&mut cols[0], |ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Armour, Ammo & Consumables")).size(13.0).strong().color(pal.cyan));
            ui.add_space(6.0);
            if d.armour_max > 0.0 {
                ui.label(
                    RichText::new(format!("Outfit armour {:.0} / {:.0}", d.armour, d.armour_max))
                        .size(12.0)
                        .color(pal.text),
                );
            }
            ui.checkbox(&mut d.full_armour, crate::i18n::translate_ui("Fill armour on both characters' saved outfits"));
            ui.add_space(8.0);
            ui.label(RichText::new(crate::i18n::translate_ui("Ammo")).size(12.0).strong().color(pal.text));
            carried_list(ui, pal, "save_ammo_list", &d.ammo, "No ammo carried in this save.");
            ui.checkbox(&mut d.refill_ammo, crate::i18n::translate_ui("Refill carried ammo to a full load"));
            ui.add_space(8.0);
            ui.label(RichText::new(crate::i18n::translate_ui("Consumables")).size(12.0).strong().color(pal.text));
            carried_list(ui, pal, "save_consumable_list", &d.consumables, "No consumables carried in this save.");
            ui.checkbox(&mut d.max_consumables, crate::i18n::translate_ui("Raise carried consumables to the most a character holds"));
            ui.add_space(4.0);
            muted_note(
                ui,
                pal,
                "Only items a character already carries are raised; nothing new is added to the inventory. The game cuts ammo above a full load back when it loads.",
            );
        });
        extras_frame(pal).show(&mut cols[1], |ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Cheats")).size(13.0).strong().color(pal.peach));
            ui.add_space(6.0);
            let found = if d.stats_loaded && d.cheats_found < 62 {
                format!(" ({} found in this save)", d.cheats_found)
            } else {
                String::new()
            };
            ui.label(RichText::new(format!("{} of 62 unlocked{found}", d.cheats_unlocked)).size(12.0).color(pal.text));
            ui.checkbox(&mut d.unlock_cheats, crate::i18n::translate_ui("Unlock all 62 cheats"));
            if d.cheats_before_story_end {
                muted_note(ui, pal, "Cheats can already be used before the story ends.");
            } else {
                ui.checkbox(&mut d.cheats_early, crate::i18n::translate_ui("Allow cheats before the story ends"));
            }
            ui.add_space(4.0);
            muted_note(
                ui,
                pal,
                "In the game: press up for the phone, hold LB + RB (L1 + R1) and press the D-pad sequence (U up, D down, L left, R right). Using a cheat turns off trophies and saving for that session.",
            );
            ui.add_space(6.0);
            if d.cheats.is_empty() {
                muted_note(ui, pal, "No cheat list read from this save.");
            }
            egui::ScrollArea::vertical().id_salt("save_cheat_list").max_height(190.0).show(ui, |ui| {
                egui::Grid::new("save_cheat_grid").num_columns(3).spacing([10.0, 3.0]).striped(true).show(ui, |ui| {
                    for c in &d.cheats {
                        ui.label(RichText::new(&c.name).size(11.5).color(pal.text));
                        ui.label(RichText::new(spaced(&c.buttons)).size(11.0).color(pal.text_muted));
                        let (txt, col) = match c.state.as_str() {
                            "on" => ("Unlocked", pal.cyan),
                            "off" => ("Locked", pal.text_muted),
                            _ => ("Not in save", pal.coral),
                        };
                        ui.label(RichText::new(txt).size(11.0).color(col));
                        ui.end_row();
                    }
                });
            });
        });
    });
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(crate::i18n::translate_ui("Time of day, health, armour, ammo, consumables and cheats."))
                .size(11.0)
                .color(pal.text_muted),
        );
    });
}
