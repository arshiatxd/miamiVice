// Upstream attribution: Built for MiamiVice Launcher v1.0.1
// (Marvisak/VIctory, trustno1-coder/VIctory-NVIDIA, fxceless/victory-fork,
// edsuuu/VI-BR-PORT, TaynanGT/Vice-Tay, vitutu1/victory-perf; GPL-3.0).
//! Unified MiamiVice desktop launcher (`MiamiVice.exe` v1.0.1).
//! Features a borderless merged Vice City chrome, animated sky background,
//! Dark/Light Miami sunset palettes, sliding sidebar, Quick Settings popup,
//! smart Auto-Optimize engine, transparent Tommy Vercetti preload progress,
//! native Windows folder pickers, and bidirectional in-game `F1` menu sync.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod embedded;
mod gpu;
mod runner;
mod saves;
mod ui;
mod updater;

use std::path::Path;
use std::process::Command;

use crate::config::{LauncherConfig, Resolution};
use crate::embedded::load_icon;
use crate::gpu::HardwareInfo;
use crate::runner::{build_launch_env, create_desktop_shortcut, victory_exe_path};
use crate::ui::MiamiViceApp;

fn run_headless_relaunch() {
    let mut hw = HardwareInfo::detect(None);
    let cfg = LauncherConfig::load_or_default(&hw);
    hw.refresh_drive(&cfg.game_exe);
    let exe = victory_exe_path(&cfg);
    if !exe.is_file() {
        return;
    }
    let env = build_launch_env(&cfg, &hw, None);
    let game_dir = Path::new(&cfg.game_exe)
        .parent()
        .unwrap_or_else(|| Path::new(&cfg.game_exe));

    if std::env::var_os("VICTORY_PRELOAD").is_some_and(|v| v == "1") {
        let _ = Command::new(&exe)
            .current_dir(&cfg.runtime_dir)
            .arg("shaders")
            .arg(game_dir)
            .arg("--jobs")
            .arg("8")
            .envs(&env)
            .status();
        let _ = Command::new(&exe)
            .current_dir(&cfg.runtime_dir)
            .args(["warm", "--used", "--jobs", "6"])
            .envs(&env)
            .status();
    }

    cfg.sync_game_xml();

    let console_arg = match cfg.resolution {
        Resolution::R1440p => "series-x",
        _ => "series-s",
    };
    let _ = Command::new(&exe)
        .current_dir(&cfg.runtime_dir)
        .arg("run")
        .arg(&cfg.game_exe)
        .arg("--console")
        .arg(console_arg)
        .arg("--execute")
        .envs(&env)
        .status();
}

fn main() -> eframe::Result<()> {
    if std::env::args().any(|a| a == "--launch") {
        run_headless_relaunch();
        return Ok(());
    }
    if std::env::args().any(|a| a == "--make-shortcut") {
        let hw = HardwareInfo::detect(None);
        let cfg = LauncherConfig::load_or_default(&hw);
        let _ = create_desktop_shortcut(&cfg);
        return Ok(());
    }

    let (_, icon) = load_icon();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("MiamiVice")
        .with_decorations(false)
        .with_resizable(true)
        .with_inner_size([1060.0, 680.0])
        .with_min_inner_size([760.0, 520.0]);
    if let Some(icon_data) = icon {
        viewport = viewport.with_icon(std::sync::Arc::new(icon_data));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "MiamiVice",
        options,
        Box::new(|cc| Ok(Box::new(MiamiViceApp::new(cc)))),
    )
}
