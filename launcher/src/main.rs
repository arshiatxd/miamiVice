#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod unzip;
mod config;
mod controller;
mod descriptions;
mod download;
mod embedded;
mod file_track;
mod gpu;
mod i18n;
mod icons;
mod modcatalog;
mod modlib;
mod modmanifest;
mod nvheap;
mod preflight;
mod runner;
mod saves;
mod sdks;
mod sm86;
mod theme;
mod tour;
mod tray;
mod ui;
mod ui_controls;
mod ui_coop;
mod ui_game;
mod ui_graphics;
mod ui_home;
mod ui_mods;
mod ui_others;
mod ui_perf;
mod ui_saves;
mod updater;
mod win_proc;
mod xboxsaves;
mod xess;

use std::path::Path;
use std::process::Command;

use crate::config::LauncherConfig;
use crate::embedded::load_icon;
use crate::gpu::HardwareInfo;
use crate::runner::{build_launch_env, create_desktop_shortcut, runtime_exe_path};
use crate::ui::MiamiViceApp;

// --- Headless Game Relauncher ---
/// Relaunches the configured profile headless when invoked with `--launch`.
fn run_headless_relaunch() {
    let mut hw = HardwareInfo::detect(None);
    let cfg = LauncherConfig::load_or_default(&hw);
    hw.refresh_drive(&cfg.game_exe);
    let exe = runtime_exe_path(&cfg);
    if !exe.is_file() {
        return;
    }
    cfg.sync_engine_settings_ini();
    cfg.sync_game_xml();
    let env = build_launch_env(&cfg, &hw, None);
    let game_dir = Path::new(&cfg.game_exe)
        .parent()
        .unwrap_or_else(|| Path::new(&cfg.game_exe));

    let preload = ["MIVC_PRELOAD", "MIAMIVICE_PRELOAD", "LARP_PRELOAD", "VICTORY_PRELOAD"]
        .into_iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| v == "1"));
    if preload {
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

    let console_arg = if cfg.effective_console_series_x() {
        "series-x"
    } else {
        "series-s"
    };
    let mut cmd = Command::new(&exe);
    cmd.current_dir(&cfg.runtime_dir)
        .arg("run")
        .arg(&cfg.game_exe)
        .arg("--console")
        .arg(console_arg)
        .arg("--execute");
    if cfg.mod_skip_intro {
        cmd.arg("--").arg("-skipToIIS");
    }
    // The session log the Play button's launches write: the desktop
    // shortcut's and the in-game menu's starts come here and wrote none.
    if let Some((out, err)) = headless_session_log() {
        cmd.stdout(out).stderr(err);
    }
    let _ = cmd.envs(&env).status();
}

/// A new `miamivice-<seconds>.log` in the launcher's logs folder, for the
/// runtime's output and its errors.
fn headless_session_log() -> Option<(std::process::Stdio, std::process::Stdio)> {
    let dir = crate::runner::logs_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let file = std::fs::File::create(dir.join(format!("miamivice-{ts}.log"))).ok()?;
    let err = file.try_clone().ok()?;
    Some((file.into(), err.into()))
}

/// Writes the Play button's launch env as sorted `KEY=VALUE` lines, then `[settings.ini]` and the
/// text a launch would sync there, to `out`; it saves no config, writes nothing to the game, starts nothing.
fn run_dump_env(out: &str) -> std::io::Result<()> {
    let mut hw = HardwareInfo::detect(None);
    let cfg = LauncherConfig::load_readonly(&hw);
    hw.refresh_drive(&cfg.game_exe);
    let env = build_launch_env(&cfg, &hw, None);
    let mut text: String = env.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    text.push_str("\n[settings.ini]\n");
    text.push_str(&cfg.engine_settings_ini_text());
    std::fs::write(out, text)
}

// --- Entry Point ---
/// Starts CLI helpers or launches the MiamiVice desktop application.
fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--dump-env") {
        let out = args.get(i + 1).filter(|a| !a.starts_with("--"));
        if !out.is_some_and(|path| run_dump_env(path).is_ok()) {
            std::process::exit(1);
        }
        return Ok(());
    }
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
