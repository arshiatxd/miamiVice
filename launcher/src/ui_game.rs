use std::path::{Path, PathBuf};

use egui::{Align, Color32, CornerRadius, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};

use crate::config::LauncherConfig;
use crate::gpu::{GameValidation, HardwareInfo, drive_space_gb, locate_game_exe_in_dir};
use crate::nvheap::{FIX_MB, HeapStatus};
use crate::theme::{Palette, helper_text, preflight_pill, primary_btn, rounded_card, save_apply_btn, soft_btn};
use crate::tour::TourAnchors;

// --- Game & Paths Panel ---
/// Renders directory pickers, SSD auto-routing controls, disk capacity readouts, and hardware preflight.
pub fn draw_game_panel(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    hw: &HardwareInfo,
    game_val: &GameValidation,
    runtime_info: &crate::file_track::RuntimeBinaryInfo,
    heap: &HeapStatus,
    on_fix_heap: &mut bool,
    anchors: &mut TourAnchors,
    on_refresh_game: &mut bool,
    on_refresh_cache: &mut bool,
    on_refresh_saves: &mut bool,
    on_save_apply: &mut bool,
    toast_out: &mut Option<String>,
) {
    rounded_card(ui, pal, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Game & Runtime Paths")).size(14.5).strong().color(pal.pink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(save_apply_btn(pal)).clicked() {
                    *on_save_apply = true;
                }
                let pick_btn = primary_btn("Select Game Folder (Auto-Detect)", pal).min_size(Vec2::new(204.0, 28.0));
                let pick_resp = ui.add(pick_btn);
                anchors.game_folder_btn = Some(pick_resp.rect);
                if pick_resp.clicked()
                    && let Some(dir) = rfd::FileDialog::new().set_title("Select Game Folder").pick_folder()
                {
                    if let Some(found) = locate_game_exe_in_dir(&dir) {
                        cfg.game_exe = found.to_string_lossy().into_owned();
                        *on_refresh_game = true;
                        *toast_out = Some("Located game executable and auto-routed Cache & Saves to fastest SSD.".into());
                    } else {
                        cfg.game_exe = dir.join("game_scarlett_master.exe").to_string_lossy().into_owned();
                        *on_refresh_game = true;
                        *toast_out = Some("Folder set, but game_scarlett_master.exe was not found inside.".into());
                    }
                }
            });
        });
        ui.add_space(6.0);

        if path_picker_row(ui, pal, "Title Executable", &mut cfg.game_exe, true, "Choose game_scarlett_master.exe") {
            *on_refresh_game = true;
        }
        path_picker_row(ui, pal, "Runtime Folder", &mut cfg.runtime_dir, false, "Choose MiamiVice runtime folder");
        if path_picker_row(ui, pal, "Cache Root", &mut cfg.cache_root, false, "Choose shader/texture cache folder") {
            cfg.cache_root_custom = true;
            *on_refresh_cache = true;
        }
        if path_picker_row(ui, pal, "Save Data Folder", &mut cfg.data_root, false, "Choose save data folder") {
            cfg.data_root_custom = true;
            *on_refresh_saves = true;
        }

        if (cfg.cache_root_custom || cfg.data_root_custom)
            && ui.add(soft_btn("Reset Cache & Save Paths to Fastest SSD", pal)).clicked()
        {
            cfg.cache_root_custom = false;
            cfg.data_root_custom = false;
            cfg.auto_assign_ssd_paths(hw);
            *on_refresh_cache = true;
            *on_refresh_saves = true;
            *toast_out = Some("Reset Cache & Save folders to fastest detected SSD.".into());
        }

        ui.horizontal_wrapped(|ui| {
            let space_badge = |ui: &mut Ui, label: &str, path: &str, warn_gb: f64| {
                if let Some((free, total)) = drive_space_gb(path) {
                    let col = if free < warn_gb { pal.coral } else { pal.text_muted };
                    ui.label(RichText::new(format!("{label}: {free:.1} GB free / {total:.0} GB")).size(11.5).color(col));
                    ui.label(RichText::new(crate::i18n::translate_ui("·")).size(11.5).color(pal.border));
                }
            };
            space_badge(ui, "Game Drive", &cfg.game_exe, 2.0);
            space_badge(ui, "Cache Drive", &cfg.cache_root, 5.0);
            if let Some((free, total)) = drive_space_gb(&cfg.data_root) {
                ui.label(RichText::new(format!("Saves Drive: {free:.1} GB free / {total:.0} GB")).size(11.5).color(if free < 1.0 { pal.coral } else { pal.text_muted }));
            }
        });
        helper_text(
            ui,
            pal,
            "Select the game folder to locate game_scarlett_master.exe; Cache Root and Saves stay on your fastest SSD automatically.",
        );
    });

    ui.add_space(12.0);
    rounded_card(ui, pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Hardware Preflight")).size(14.5).strong().color(pal.pink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(primary_btn("Auto-Optimize", pal)).clicked() {
                    let (sl_ok, fsr_ok) = cfg.sdk_presence();
                    *toast_out = Some(cfg.apply_auto_optimize(hw, sl_ok, fsr_ok));
                }
            });
        });
        ui.add_space(6.0);

        let vram_gb = (hw.vram_mb as f64 / 1024.0).round() as u64;
        let ram_gb = (hw.total_ram_mb as f64 / 1024.0).round() as u64;
        let runtime_ok = runtime_info.exists;
        let pagefile_small = hw.page_file_small(cfg.effective_console_series_x());

        ui.columns(3, |cols| {
            preflight_pill(
                &mut cols[0],
                pal,
                "CPU & AVX2",
                &format!("{} · AVX2 {}", hw.cpu_topology.summary_label(), if hw.avx2_supported { "OK" } else { "MISSING" }),
                hw.avx2_supported && hw.logical_cpus >= 6,
            );
            preflight_pill(
                &mut cols[1],
                pal,
                "GPU & VRAM",
                &match heap {
                    HeapStatus::Set(mb) | HeapStatus::OldName(mb) => format!("{} ({} GB) · shader heap {mb} MiB", hw.gpu_name, vram_gb),
                    HeapStatus::Default => format!("{} ({} GB) · shader heap 512 MiB", hw.gpu_name, vram_gb),
                    _ => format!("{} ({} GB)", hw.gpu_name, vram_gb),
                },
                hw.vram_mb >= 7_200 && !heap.needs_fix(),
            );
            let ram_txt = if hw.commit_limit_mb == 0 {
                format!("{ram_gb} GB")
            } else {
                format!("{ram_gb} GB · page file {:.1} GB", hw.page_file_mb() as f64 / 1024.0)
            };
            preflight_pill(
                &mut cols[2],
                pal,
                "System RAM",
                &ram_txt,
                hw.total_ram_mb >= 14_000 && !pagefile_small,
            );
        });
        if pagefile_small {
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "The Windows page file is {:.1} GB (commit {:.1} GB). Set it to System managed or >=16 GB on an SSD (or switch to Series S on <=16 GB RAM).",
                    hw.page_file_mb() as f64 / 1024.0,
                    hw.commit_limit_mb as f64 / 1024.0
                ))
                .size(12.0)
                .color(pal.pink),
            );
        }
        if heap.needs_fix() || matches!(heap, HeapStatus::Fixing | HeapStatus::Failed(_)) {
            ui.add_space(6.0);
            let msg = match heap {
                HeapStatus::Fixing => format!(
                    "Raising the NVIDIA shader heap to {FIX_MB} MiB. Accept the Windows Administrator prompt to continue."
                ),
                HeapStatus::Failed(why) => format!(
                    "The NVIDIA shader heap was not raised: {why}. You can try again, or run MiamiViceRuntime.exe nv-profile --mb {FIX_MB} from an Administrator PowerShell."
                ),
                HeapStatus::OldName(_) => "The NVIDIA app names recordings after the driver profile that holds the shader heap setting, still called \"Larp (shader heap)\". Rename it to MiamiVice (needs Administrator; the shader heap stays as it is).".to_owned(),
                HeapStatus::Set(mb) => format!(
                    "The NVIDIA shader heap is {mb} MiB. Raise it to {FIX_MB} MiB to avoid device lost crashes (0x887A0005) in long sessions."
                ),
                _ => format!(
                    "The NVIDIA shader heap is at the driver's default 512 MiB, which can end long sessions in a device lost crash (0x887A0005). Raise it to {FIX_MB} MiB (needs Administrator, applies from the next game start)."
                ),
            };
            ui.label(RichText::new(msg).size(12.0).color(pal.pink));
            if !matches!(heap, HeapStatus::Fixing) {
                ui.add_space(4.0);
                let label = if matches!(heap, HeapStatus::Failed(_)) { "Try Again".to_owned() } else if matches!(heap, HeapStatus::OldName(_)) { "Rename Profile to MiamiVice".to_owned() } else { format!("Raise Shader Heap to {FIX_MB} MiB") };
                if ui
                    .add(soft_btn(&label, pal))
                    .on_hover_text(format!("Runs MiamiViceRuntime.exe nv-profile --mb {FIX_MB} as Administrator"))
                    .clicked()
                {
                    *on_fix_heap = true;
                }
            }
        }
        ui.add_space(6.0);
        ui.columns(3, |cols| {
            preflight_pill(
                &mut cols[0],
                pal,
                "Game Storage",
                &format!("{}{}", hw.game_drive_label, if hw.game_is_hdd { " (SSD cache active)" } else { "" }),
                !hw.game_is_hdd,
            );
            let game_files_txt = if game_val.exe_found {
                format!("Valid · {} .rpf packs", game_val.rpf_count)
            } else {
                "game_scarlett_master.exe missing".into()
            };
            preflight_pill(
                &mut cols[1],
                pal,
                "Game Files",
                &game_files_txt,
                game_val.exe_found && game_val.shaders_rpf_found,
            );
            let rt_label = if runtime_ok {
                let sz = crate::download::human_bytes(runtime_info.size_bytes);
                let mut parts = vec![sz];
                if let Some(ref pe) = runtime_info.pe_version {
                    parts.push(format!("v{pe}"));
                }
                if !runtime_info.sha256_short.is_empty() {
                    parts.push(format!("SHA {}", runtime_info.sha256_short));
                }
                parts.join(" · ")
            } else {
                "MiamiViceRuntime.exe missing".into()
            };
            preflight_pill(
                &mut cols[2],
                pal,
                "Runtime Binary",
                &rt_label,
                runtime_ok,
            );
        });
    });
}

/// Renders a single labeled path text box with an icon file/folder picker button.
fn path_picker_row(
    ui: &mut Ui,
    pal: &Palette,
    label: &str,
    value: &mut String,
    is_exe: bool,
    dialog_title: &str,
) -> bool {
    let mut changed = false;
    let label_w = 132.0;
    let btn_w = 34.0;
    let open_w = 50.0;
    let row_w = ui.available_width().min(740.0);
    let field_w = (row_w - label_w - btn_w - open_w - 46.0).max(150.0);

    ui.horizontal(|ui| {
        ui.set_max_width(row_w);
        ui.add_sized([label_w, 28.0], egui::Label::new(RichText::new(label).color(pal.text_muted)));
        if ui.add_sized([field_w, 28.0], egui::TextEdit::singleline(value).margin(Margin::symmetric(10, 6))).changed() {
            changed = true;
        }
        let (btn_rect, resp) = ui.allocate_exact_size(Vec2::new(btn_w, 28.0), Sense::click());
        let bg = if resp.hovered() { pal.pink_deep } else { pal.card_alt };
        let fg = if resp.hovered() { Color32::WHITE } else { pal.peach };
        ui.painter().rect(btn_rect, CornerRadius::same(5), bg, Stroke::new(1.0_f32, pal.border), egui::StrokeKind::Inside);
        let c = btn_rect.center();
        ui.painter().rect_filled(Rect::from_min_size(Pos2::new(c.x - 8.0, c.y - 7.0), Vec2::new(7.0, 4.0)), CornerRadius::same(2), fg);
        ui.painter().rect_filled(Rect::from_min_size(Pos2::new(c.x - 8.0, c.y - 4.0), Vec2::new(16.0, 11.0)), CornerRadius::same(2), fg);
        if resp.on_hover_text(dialog_title).clicked() {
            let start = PathBuf::from(value.as_str());
            let dir = if is_exe {
                start.parent().unwrap_or_else(|| Path::new(".")).to_path_buf()
            } else if start.is_dir() {
                start
            } else {
                PathBuf::from(".")
            };
            let picked = if is_exe {
                rfd::FileDialog::new().set_title(dialog_title).set_directory(&dir).add_filter("Executable", &["exe"]).pick_file()
            } else {
                rfd::FileDialog::new().set_title(dialog_title).set_directory(&dir).pick_folder()
            };
            if let Some(p) = picked {
                *value = p.to_string_lossy().into_owned();
                changed = true;
            }
        }
        if ui
            .add_sized([open_w, 28.0], crate::theme::soft_btn("Open", pal))
            .on_hover_text(crate::i18n::translate_ui("Open folder in Explorer"))
            .clicked()
        {
            let p = PathBuf::from(value.as_str());
            let dir = if is_exe {
                p.parent().map(Path::to_path_buf).unwrap_or_default()
            } else {
                p
            };
            if dir.exists() {
                crate::runner::open_folder(&dir);
            }
        }
    });
    ui.add_space(6.0);
    changed
}
