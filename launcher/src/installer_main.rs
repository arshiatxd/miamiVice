#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// --- Setup Wizard State & Extraction ---

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin,
    ProgressBar, RichText, Stroke, Vec2,
};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(has_embedded_bundle)]
const EMBEDDED_BUNDLE_ZIP: &[u8] = include_bytes!("../bundle/MiamiVice-win64.zip");

#[cfg(has_embedded_icon)]
const ICON_ICO: &[u8] = include_bytes!("../assets/miamivice.ico");

#[cfg(has_embedded_logo)]
const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

#[cfg(has_embedded_fonts)]
const UI_REGULAR_TTF: &[u8] = include_bytes!("../assets/ui_regular.ttf");
#[cfg(has_embedded_fonts)]
const UI_BOLD_TTF: &[u8] = include_bytes!("../assets/ui_bold.ttf");

/// Current page in the MiamiVice setup wizard flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Welcome,
    Options,
    Installing,
    Done,
}

/// Shared progress, status text, and logs updated by the installer thread.
#[derive(Default)]
struct InstallState {
    progress: f32,
    status: String,
    logs: Vec<String>,
    finished: bool,
    error: Option<String>,
}

/// Root eframe application state for the standalone installer wizard.
struct InstallerApp {
    step: Step,
    install_dir: String,
    desktop_shortcut: bool,
    start_menu_shortcut: bool,
    register_uninstall: bool,
    launch_after: bool,
    logo_tex: Option<egui::TextureHandle>,
    state: Arc<Mutex<InstallState>>,
}

/// Parsed command-line options controlling silent update mode and target directory.
struct CliOptions {
    silent: bool,
    dir: Option<PathBuf>,
}

/// Queries the raw `InstallLocation` value from the MiamiVice uninstall registry entry.
fn query_uninstall_install_location() -> Option<String> {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("reg.exe");
        cmd.args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\MiamiVice",
            "/v",
            "InstallLocation",
        ]);
        hide_window(&mut cmd);
        let out = cmd.output().ok()?;
        if !out.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            if let Some((_, val)) = line.split_once("REG_SZ") {
                return Some(val.trim().trim_matches('"').to_owned());
            }
        }
    }
    None
}

/// Returns the existing MiamiVice install folder from the registry when it still contains runtime files.
fn detect_existing_registry_install_dir() -> Option<String> {
    let candidate = query_uninstall_install_location()?;
    let p = Path::new(&candidate);
    if !candidate.is_empty()
        && p.is_dir()
        && (p.join("MiamiVice.exe").is_file()
            || p.join("MiamiViceRuntime.exe").is_file()
            || p.join("victory.exe").is_file())
    {
        Some(candidate)
    } else {
        None
    }
}

/// Checks whether the Windows Installed Apps entry is already registered for MiamiVice.
fn has_uninstall_registry_entry() -> bool {
    query_uninstall_install_location().is_some()
}

/// Normalizes a `--dir` CLI argument while preserving Windows drive roots like `F:\`.
fn clean_dir_arg(raw: &str) -> Option<PathBuf> {
    let stripped = raw.trim().trim_matches('"');
    let without_trailing_dot = stripped.strip_suffix("\\.").or_else(|| stripped.strip_suffix("/.")).unwrap_or(stripped);
    let trimmed = without_trailing_dot.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        Some(PathBuf::from(format!("{trimmed}\\")))
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// Parses `--silent` (`/S`) and `--dir <path>` / `--dir=<path>` from installer CLI arguments.
fn parse_cli_options<I, S>(args: I) -> CliOptions
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let items: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let mut silent = false;
    let mut dir = None;
    let mut i = 1usize;
    while i < items.len() {
        let arg = items[i].trim();
        if arg.eq_ignore_ascii_case("--silent") || arg.eq_ignore_ascii_case("/S") {
            silent = true;
        } else if let Some(val) = arg.strip_prefix("--dir=") {
            if let Some(p) = clean_dir_arg(val) {
                dir = Some(p);
            }
        } else if arg.eq_ignore_ascii_case("--dir")
            && let Some(next) = items.get(i + 1)
        {
            if let Some(p) = clean_dir_arg(next) {
                dir = Some(p);
            }
            i += 1;
        }
        i += 1;
    }
    CliOptions { silent, dir }
}

/// Returns an existing install directory if detected, or the default per-user LOCALAPPDATA path.
fn default_install_dir() -> String {
    if let Some(existing) = detect_existing_registry_install_dir() {
        return existing;
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local)
            .join("MiamiVice")
            .to_string_lossy()
            .into_owned()
    } else {
        r"C:\MiamiVice".to_string()
    }
}

/// Hides console windows for spawned helper commands on Windows.
fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
}

/// Recursively copies loose distribution files when no bundle archive is embedded.
#[cfg(not(has_embedded_bundle))]
fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    if !src.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Waits briefly for running executables in `dir` to become writable after exit.
fn wait_exe_unlocked(dir: &Path) {
    for name in [
        "MiamiVice.exe",
        "MiamiViceUninstall.exe",
        "MiamiViceRuntime.exe",
        "victory.exe",
    ] {
        let exe = dir.join(name);
        if !exe.is_file() {
            continue;
        }
        for _ in 0..15 {
            if std::fs::OpenOptions::new().write(true).open(&exe).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
}

/// Removes legacy `victory.exe` once `MiamiViceRuntime.exe` is present in the folder.
fn cleanup_legacy_runtime(install_dir: &Path) {
    if install_dir.join("MiamiViceRuntime.exe").is_file() {
        let legacy = install_dir.join("victory.exe");
        if legacy.is_file() {
            let _ = std::fs::remove_file(legacy);
        }
    }
}

fn is_stale_dev_game_path_with(path: &str, file_exists: bool) -> bool {
    !file_exists && path.trim().eq_ignore_ascii_case(r"F:\ggs\videogame2\game_scarlett_master.exe")
}

/// Migrates existing launcher JSON on update (enables startup pipeline hold for pre-v1 configs,
/// restores native `-1.5` mip bias for pre-v2 configs, and clears non-existent dev `game_exe` paths).
fn migrate_existing_launcher_config(install_dir: &Path) -> bool {
    migrate_existing_launcher_config_with(install_dir, |p| Path::new(p).is_file())
}

fn migrate_legacy_engine_settings_ini(data_root: &Path) {
    let ini_path = data_root.join("7952987A").join("settings.ini");
    let Ok(existing) = std::fs::read_to_string(&ini_path) else {
        return;
    };
    let line_ending = if existing.contains("\r\n") { "\r\n" } else { "\n" };
    let had_bom = existing.starts_with('\u{FEFF}');
    let mut changed = false;
    let lines: Vec<String> = existing
        .trim_start_matches('\u{FEFF}')
        .lines()
        .map(|line| {
            let trimmed = line.trim();
            if matches!(
                trimmed,
                "manual_mip_bias = 0"
                    | "manual_mip_bias = 0.5"
                    | "manual_mip_bias = 0.25"
            ) {
                changed = true;
                "manual_mip_bias = default".to_owned()
            } else if trimmed == "decoration_resolution_shift = 1" {
                changed = true;
                "decoration_resolution_shift = default".to_owned()
            } else if trimmed == "max_tex_upgrades_per_frame = 2" {
                changed = true;
                "max_tex_upgrades_per_frame = default".to_owned()
            } else {
                line.to_owned()
            }
        })
        .collect();
    if !changed {
        return;
    }
    let mut out = String::with_capacity(existing.len() + 64);
    if had_bom {
        out.push('\u{FEFF}');
    }
    out.push_str(&lines.join(line_ending));
    if existing.ends_with('\n') {
        out.push_str(line_ending);
    }
    let _ = std::fs::write(&ini_path, out);
}

fn migrate_existing_launcher_config_with(
    install_dir: &Path,
    file_exists: impl Fn(&str) -> bool,
) -> bool {
    let cfg_path = install_dir.join("miamivice_launcher.json");
    let Ok(text) = std::fs::read_to_string(&cfg_path) else {
        return false;
    };
    let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    let Some(obj) = val.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    let rev = obj
        .get("config_revision")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if rev < 1 {
        obj.insert("skip_startup_pipeline_hold".into(), serde_json::Value::Bool(false));
        changed = true;
    }
    if rev < 2 {
        let reset_mip = obj
            .get("mip_lod_bias")
            .and_then(|v| v.as_f64())
            .is_none_or(|bias| bias >= -0.05);
        if reset_mip {
            obj.insert("mip_lod_bias".into(), serde_json::Value::from(-1.5));
        }
        obj.insert("config_revision".into(), serde_json::Value::from(2u64));
        let data_root = obj
            .get("data_root")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\miamivice-data"));
        migrate_legacy_engine_settings_ini(&data_root);
        changed = true;
    }
    if let Some(g) = obj.get("game_exe").and_then(|v| v.as_str())
        && is_stale_dev_game_path_with(g, file_exists(g))
    {
        obj.insert("game_exe".into(), serde_json::Value::String(String::new()));
        changed = true;
    }
    if !changed {
        return false;
    }
    let Ok(pretty) = serde_json::to_string_pretty(&val) else {
        return false;
    };
    std::fs::write(&cfg_path, pretty).is_ok()
}

/// Checks whether `MiamiViceRuntime.exe` needs the 2048 MiB NVIDIA shader heap profile and attempts to apply it.
fn ensure_nvidia_shader_heap(install_dir: &Path) -> Option<String> {
    let runtime = install_dir.join("MiamiViceRuntime.exe");
    if !runtime.is_file() {
        return None;
    }
    let mut check = Command::new(&runtime);
    check.arg("nv-profile");
    hide_window(&mut check);
    let out = check.output().ok()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let needs_profile = stdout.lines().any(|line| {
        line.contains("MiamiViceRuntime.exe")
            && (line.contains("in no profile") || line.contains("shader heap not set"))
    });
    if !needs_profile {
        return None;
    }
    let mut apply = Command::new(&runtime);
    apply.args(["nv-profile", "--mb", "2048"]);
    hide_window(&mut apply);
    match apply.output() {
        Ok(res) if res.status.success() => {
            Some("NVIDIA shader heap profile set to 2048 MiB for MiamiViceRuntime.exe.".into())
        }
        _ => Some(
            "Note: run MiamiViceRuntime.exe nv-profile --mb 2048 from Administrator PowerShell to raise NVIDIA shader heap to 2048 MiB."
                .into(),
        ),
    }
}

/// Normalizes a folder picked via Browse so existing MiamiVice folders are not nested twice.
fn choose_browse_install_dir(folder: &Path) -> PathBuf {
    let already_named = folder
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("MiamiVice"));
    let has_install = folder.join("MiamiVice.exe").is_file()
        || folder.join("MiamiViceRuntime.exe").is_file()
        || folder.join("victory.exe").is_file()
        || folder.join("miamivice_launcher.json").is_file();
    if already_named || has_install {
        folder.to_path_buf()
    } else {
        folder.join("MiamiVice")
    }
}

/// Extracts the embedded bundle, creates optional shortcuts, and registers uninstall metadata.
fn run_install(
    install_dir: PathBuf,
    desktop_shortcut: bool,
    start_menu_shortcut: bool,
    register_uninstall: bool,
    state: Option<Arc<Mutex<InstallState>>>,
) -> Result<(), String> {
    let push = |prog: f32, msg: &str| {
        if let Some(st_arc) = &state
            && let Ok(mut st) = st_arc.lock()
        {
            st.progress = prog;
            st.status = msg.to_string();
            st.logs.push(msg.to_string());
        }
    };

    push(0.10, &format!("Creating install folder: {}", install_dir.display()));
    std::fs::create_dir_all(&install_dir).map_err(|e| format!("Cannot create folder: {e}"))?;
    wait_exe_unlocked(&install_dir);

    #[cfg(has_embedded_bundle)]
    {
        push(0.28, "Extracting MiamiVice runtime and launcher files...");
        let temp_zip = std::env::temp_dir().join("miamivice_setup_payload.zip");
        std::fs::write(&temp_zip, EMBEDDED_BUNDLE_ZIP)
            .map_err(|e| format!("Failed writing temp payload: {e}"))?;
        let ps_cmd = format!(
            "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            temp_zip.display().to_string().replace('\'', "''"),
            install_dir.display().to_string().replace('\'', "''"),
        );
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_cmd]);
        hide_window(&mut cmd);
        let out = cmd.output().map_err(|e| format!("Expand-Archive failed: {e}"))?;
        let _ = std::fs::remove_file(&temp_zip);
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("Extraction failed: {err}"));
        }
    }

    #[cfg(not(has_embedded_bundle))]
    {
        push(0.28, "Copying MiamiVice files from package directory...");
        let src_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        for rel in [
            "MiamiVice.exe",
            "MiamiViceUninstall.exe",
            "MiamiViceRuntime.exe",
            "miamivice.ico",
            "README.md",
            "LICENSE",
            "msvcp140.dll",
            "vcruntime140.dll",
            "vcruntime140_1.dll",
            "Get-NVIDIA-DLSS.cmd",
            "Get-AMD-FSR.cmd",
            r"target\dist\MiamiViceRuntime.exe",
            r"target\release\MiamiViceRuntime.exe",
        ] {
            let s = src_dir.join(rel);
            if s.is_file() {
                let d = install_dir.join(rel);
                if let Some(p) = d.parent() {
                    let _ = std::fs::create_dir_all(p);
                }
                std::fs::copy(&s, &d).map_err(|e| format!("Copy {rel}: {e}"))?;
            }
        }
        let scripts_src = src_dir.join("scripts");
        if scripts_src.is_dir() {
            copy_dir_recursive(&scripts_src, &install_dir.join("scripts"))?;
        }
    }

    cleanup_legacy_runtime(&install_dir);
    if migrate_existing_launcher_config(&install_dir) {
        push(0.55, "Updated existing launcher config to keep startup pipeline hold active.");
    }
    if let Some(msg) = ensure_nvidia_shader_heap(&install_dir) {
        push(0.60, &msg);
    }

    let exe_path = install_dir.join("MiamiVice.exe");
    let ico_path = install_dir.join("miamivice.ico");
    let ico_arg = if ico_path.is_file() {
        ico_path.to_string_lossy().into_owned()
    } else {
        exe_path.to_string_lossy().into_owned()
    };

    if desktop_shortcut {
        push(0.65, "Creating Desktop shortcut...");
        let ps = format!(
            "$ws=New-Object -ComObject WScript.Shell; \
             $lnk=$ws.CreateShortcut([Environment]::GetFolderPath('Desktop') + '\\MiamiVice.lnk'); \
             $lnk.TargetPath='{}'; $lnk.WorkingDirectory='{}'; $lnk.IconLocation='{},0'; $lnk.Save()",
            exe_path.display().to_string().replace('\'', "''"),
            install_dir.display().to_string().replace('\'', "''"),
            ico_arg.replace('\'', "''"),
        );
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps]);
        hide_window(&mut cmd);
        let _ = cmd.output();
    }

    if start_menu_shortcut {
        push(0.78, "Creating Start Menu shortcut...");
        let uninstall_exe = install_dir.join("MiamiViceUninstall.exe");
        let uninstall_ps = if uninstall_exe.is_file() {
            format!(
                "; $ulnk=$ws.CreateShortcut($sm + '\\Uninstall MiamiVice.lnk'); \
                 $ulnk.TargetPath='{}'; $ulnk.WorkingDirectory='{}'; $ulnk.IconLocation='{},0'; $ulnk.Save()",
                uninstall_exe.display().to_string().replace('\'', "''"),
                install_dir.display().to_string().replace('\'', "''"),
                uninstall_exe.display().to_string().replace('\'', "''"),
            )
        } else {
            String::new()
        };
        let ps = format!(
            "$sm=[Environment]::GetFolderPath('Programs') + '\\MiamiVice'; \
             New-Item -ItemType Directory -Force -Path $sm | Out-Null; \
             $ws=New-Object -ComObject WScript.Shell; \
             $lnk=$ws.CreateShortcut($sm + '\\MiamiVice.lnk'); \
             $lnk.TargetPath='{}'; $lnk.WorkingDirectory='{}'; $lnk.IconLocation='{},0'; $lnk.Save(){}",
            exe_path.display().to_string().replace('\'', "''"),
            install_dir.display().to_string().replace('\'', "''"),
            ico_arg.replace('\'', "''"),
            uninstall_ps,
        );
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps]);
        hide_window(&mut cmd);
        let _ = cmd.output();
    }

    if register_uninstall {
        push(0.90, "Registering uninstaller & Windows Installed Apps entry...");
        let legacy_cmd = install_dir.join("uninstall.cmd");
        if legacy_cmd.is_file() {
            let _ = std::fs::remove_file(&legacy_cmd);
        }
        let uninstall_exe = install_dir.join("MiamiViceUninstall.exe");
        let uninstall_cmd_str = format!("\"{}\"", uninstall_exe.display());

        let ps_reg = format!(
            "$k='HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\MiamiVice'; \
             New-Item -Path $k -Force | Out-Null; \
             Set-ItemProperty -Path $k -Name 'DisplayName' -Value 'MiamiVice'; \
             Set-ItemProperty -Path $k -Name 'DisplayVersion' -Value '{}'; \
             Set-ItemProperty -Path $k -Name 'Publisher' -Value 'MiamiVice'; \
             Set-ItemProperty -Path $k -Name 'InstallLocation' -Value '{}'; \
             Set-ItemProperty -Path $k -Name 'DisplayIcon' -Value '{}'; \
             Set-ItemProperty -Path $k -Name 'UninstallString' -Value '{}'; \
             Set-ItemProperty -Path $k -Name 'NoModify' -Type DWord -Value 1; \
             Set-ItemProperty -Path $k -Name 'NoRepair' -Type DWord -Value 1",
            APP_VERSION,
            install_dir.display().to_string().replace('\'', "''"),
            ico_arg.replace('\'', "''"),
            uninstall_cmd_str.replace('\'', "''"),
        );
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_reg]);
        hide_window(&mut cmd);
        let _ = cmd.output();
    }

    push(1.0, &format!("MiamiVice v{APP_VERSION} installed successfully!"));
    Ok(())
}

// --- Wizard UI & Entry Point ---
impl InstallerApp {
    /// Initializes installer fonts, theme visuals, logo texture, and prefilled destination folder.
    fn new(cc: &eframe::CreationContext<'_>, dir_override: Option<PathBuf>) -> Self {
        let mut fonts = FontDefinitions::default();
        #[cfg(has_embedded_fonts)]
        {
            fonts.font_data.insert(
                "ui_reg".into(),
                FontData::from_static(UI_REGULAR_TTF).into(),
            );
            fonts.font_data.insert(
                "ui_bold".into(),
                FontData::from_static(UI_BOLD_TTF).into(),
            );
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "ui_reg".into());
        }
        cc.egui_ctx.set_fonts(fonts);

        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(18, 9, 30);
        visuals.window_fill = Color32::from_rgb(24, 12, 38);
        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(31, 16, 48);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(46, 22, 68);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(64, 28, 92);
        visuals.widgets.active.bg_fill = Color32::from_rgb(255, 51, 102);
        cc.egui_ctx.set_visuals(visuals);

        let logo_tex = {
            #[cfg(has_embedded_logo)]
            {
                image::load_from_memory(LOGO_PNG).ok().map(|im| {
                    let rgba = im.to_rgba8();
                    let sz = [rgba.width() as usize, rgba.height() as usize];
                    let ci = egui::ColorImage::from_rgba_unmultiplied(sz, rgba.as_raw());
                    cc.egui_ctx
                        .load_texture("setup_logo", ci, egui::TextureOptions::LINEAR)
                })
            }
            #[cfg(not(has_embedded_logo))]
            {
                None
            }
        };

        Self {
            step: Step::Welcome,
            install_dir: dir_override
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(default_install_dir),
            desktop_shortcut: true,
            start_menu_shortcut: true,
            register_uninstall: true,
            launch_after: true,
            logo_tex,
            state: Arc::new(Mutex::new(InstallState::default())),
        }
    }

    /// Spawns background installation worker thread and transitions to progress step.
    fn start_install(&mut self) {
        self.step = Step::Installing;
        let dir = PathBuf::from(self.install_dir.trim());
        let dsk = self.desktop_shortcut;
        let sm = self.start_menu_shortcut;
        let reg = self.register_uninstall;
        let st = Arc::clone(&self.state);
        std::thread::spawn(move || {
            let res = run_install(dir, dsk, sm, reg, Some(Arc::clone(&st)));
            if let Ok(mut guard) = st.lock() {
                guard.finished = true;
                if let Err(e) = res {
                    guard.error = Some(e.clone());
                    guard.status = format!("Error: {e}");
                    guard.logs.push(format!("ERROR: {e}"));
                }
            }
        });
    }
}

impl eframe::App for InstallerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let accent = Color32::from_rgb(255, 72, 130);
        let cyan = Color32::from_rgb(71, 212, 255);
        let muted = Color32::from_rgb(178, 164, 200);

        if self.step == Step::Installing {
            let finished_ok = {
                let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.finished && guard.error.is_none()
            };
            if finished_ok {
                self.step = Step::Done;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
            }
        }

        egui::TopBottomPanel::bottom("setup_footer")
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(18, 9, 30))
                    .inner_margin(Margin::symmetric(22, 14)),
            )
            .show_separator_line(false)
            .show(ctx, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let primary = |label: &str| {
                        egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
                            .fill(accent)
                            .min_size(Vec2::new(108.0, 34.0))
                            .corner_radius(CornerRadius::same(6))
                    };
                    let secondary = |label: &str| {
                        egui::Button::new(RichText::new(label).color(Color32::WHITE))
                            .min_size(Vec2::new(92.0, 34.0))
                            .corner_radius(CornerRadius::same(6))
                    };
                    match self.step {
                        Step::Welcome => {
                            if ui.add(primary("Next >")).clicked() {
                                self.step = Step::Options;
                            }
                            ui.add_space(6.0);
                            if ui.add(secondary("Cancel")).clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }
                        Step::Options => {
                            if ui.add(primary("Install")).clicked() {
                                self.start_install();
                            }
                            ui.add_space(6.0);
                            if ui.add(secondary("< Back")).clicked() {
                                self.step = Step::Welcome;
                            }
                        }
                        Step::Installing => {
                            let has_err = self
                                .state
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .error
                                .is_some();
                            if has_err && ui.add(secondary("Close")).clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }
                        Step::Done => {
                            if ui.add(primary("Finish")).clicked() {
                                if self.launch_after {
                                    let exe = PathBuf::from(self.install_dir.trim())
                                        .join("MiamiVice.exe");
                                    if exe.is_file() {
                                        let _ = Command::new(&exe)
                                            .current_dir(self.install_dir.trim())
                                            .spawn();
                                    }
                                }
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(18, 9, 30))
                    .inner_margin(Margin {
                        left: 22,
                        right: 22,
                        top: 18,
                        bottom: 4,
                    }),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.logo_tex {
                        let aspect = tex.aspect_ratio();
                        let h = 42.0;
                        ui.add(egui::Image::new((tex.id(), Vec2::new(h * aspect, h))));
                        ui.add_space(12.0);
                    }
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!("MiamiVice Setup Wizard  v{APP_VERSION}"))
                                .size(19.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.label(
                            RichText::new("Optimized PC Runtime, Shader Compiler & Launcher")
                                .size(12.0)
                                .color(muted),
                        );
                    });
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(10.0);

                let card = egui::Frame::new()
                    .fill(Color32::from_rgb(28, 14, 44))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(78, 36, 110)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(16));

                card.show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_min_height((ui.available_height() - 4.0).max(170.0));
                    match self.step {
                        Step::Welcome => {
                            ui.label(
                                RichText::new("Welcome to MiamiVice Setup")
                                    .size(16.0)
                                    .strong()
                                    .color(cyan),
                            );
                            ui.add_space(8.0);
                            ui.label(
                                "This wizard installs the MiamiVice desktop launcher, the AVX2-optimized \
                                 MiamiViceRuntime.exe runtime, and helper scripts for optional NVIDIA DLSS / AMD FSR \
                                 SDK downloads.",
                            );
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(
                                    "Note: No game files or keys are included. After setup completes, point \
                                     the launcher to your local copy in Game & Paths.",
                                )
                                .size(12.0)
                                .color(muted),
                            );
                        }
                        Step::Options => {
                            ui.label(
                                RichText::new("Destination & Shortcuts")
                                    .size(16.0)
                                    .strong()
                                    .color(cyan),
                            );
                            ui.add_space(8.0);
                            ui.label("Install folder:");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.install_dir)
                                        .desired_width(355.0),
                                );
                                if ui.button("Browse...").clicked()
                                    && let Some(folder) = rfd::FileDialog::new().pick_folder()
                                {
                                    self.install_dir = choose_browse_install_dir(&folder)
                                        .to_string_lossy()
                                        .into_owned();
                                }
                            });
                            ui.add_space(10.0);
                            ui.checkbox(&mut self.desktop_shortcut, "Create Desktop shortcut");
                            ui.checkbox(&mut self.start_menu_shortcut, "Create Start Menu shortcut");
                            ui.checkbox(
                                &mut self.register_uninstall,
                                "Register in Windows Installed Apps (Add/Remove Programs)",
                            );
                        }
                        Step::Installing => {
                            let (prog, status, logs, err) = {
                                let g = self.state.lock().unwrap_or_else(|e| e.into_inner());
                                (g.progress, g.status.clone(), g.logs.clone(), g.error.clone())
                            };
                            ui.label(
                                RichText::new(if err.is_some() {
                                    "Installation Failed"
                                } else {
                                    "Installing MiamiVice..."
                                })
                                .size(16.0)
                                .strong()
                                .color(if err.is_some() { accent } else { cyan }),
                            );
                            ui.add_space(8.0);
                            ui.add(ProgressBar::new(prog).animate(err.is_none()).show_percentage());
                            ui.add_space(6.0);
                            ui.label(RichText::new(status).color(muted));
                            ui.add_space(8.0);
                            egui::ScrollArea::vertical()
                                .max_height(105.0)
                                .show(ui, |ui| {
                                    for line in logs {
                                        ui.label(
                                            RichText::new(line)
                                                .font(FontId::monospace(11.0))
                                                .color(muted),
                                        );
                                    }
                                });
                        }
                        Step::Done => {
                            ui.label(
                                RichText::new("Installation Complete")
                                    .size(16.0)
                                    .strong()
                                    .color(cyan),
                            );
                            ui.add_space(8.0);
                            ui.label(format!(
                                "MiamiVice v{APP_VERSION} has been installed to:\n{}",
                                self.install_dir
                            ));
                            ui.add_space(12.0);
                            ui.checkbox(&mut self.launch_after, "Launch MiamiVice now");
                        }
                    }
                });
            });
    }
}

/// Launches silent CLI installation or the interactive setup wizard window.
fn main() -> eframe::Result<()> {
    let cli = parse_cli_options(std::env::args());
    if cli.silent {
        let dir = cli.dir.unwrap_or_else(|| PathBuf::from(default_install_dir()));
        let refresh_reg = has_uninstall_registry_entry();
        let _ = run_install(dir, false, false, refresh_reg, None);
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([560.0, 420.0])
        .with_resizable(false)
        .with_title(format!("MiamiVice Setup v{APP_VERSION}"));

    #[cfg(has_embedded_icon)]
    if let Ok(im) = image::load_from_memory(ICON_ICO) {
        let rgba = im.to_rgba8();
        let (w, h) = rgba.dimensions();
        viewport = viewport.with_icon(egui::IconData {
            rgba: rgba.into_raw(),
            width: w,
            height: h,
        });
    }

    let initial_dir = cli.dir;
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "MiamiVice Setup",
        options,
        Box::new(move |cc| Ok(Box::new(InstallerApp::new(cc, initial_dir)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cli_options_handles_silent_and_dir_forms() {
        let c1 = parse_cli_options(["MiamiViceSetup.exe", "--silent", "--dir", r"F:\MiamiVice\"]);
        assert!(c1.silent);
        assert_eq!(c1.dir, Some(PathBuf::from(r"F:\MiamiVice")));

        let c2 = parse_cli_options(["MiamiViceSetup.exe", r"--dir=D:\Games\MiamiVice"]);
        assert!(!c2.silent);
        assert_eq!(c2.dir, Some(PathBuf::from(r"D:\Games\MiamiVice")));
    }

    #[test]
    fn choose_browse_install_dir_avoids_double_nesting() {
        assert_eq!(
            choose_browse_install_dir(Path::new(r"F:\Games")),
            PathBuf::from(r"F:\Games\MiamiVice")
        );
        assert_eq!(
            choose_browse_install_dir(Path::new(r"F:\MiamiVice")),
            PathBuf::from(r"F:\MiamiVice")
        );
    }

    #[test]
    fn migrate_existing_launcher_config_resets_legacy_hold_and_mip_bias() {
        let tmp = std::env::temp_dir().join(format!("mivc_inst_mig_{}", std::process::id()));
        let data_dir = tmp.join("data");
        let title_dir = data_dir.join("7952987A");
        let _ = std::fs::create_dir_all(&title_dir);
        let cfg_path = tmp.join("miamivice_launcher.json");
        let ini_path = title_dir.join("settings.ini");
        std::fs::write(
            &ini_path,
            "[untested]\nmanual_mip_bias = 0.5\ndecoration_resolution_shift = 1\nmax_tex_upgrades_per_frame = 2\n",
        )
        .unwrap();
        std::fs::write(
            &cfg_path,
            serde_json::json!({
                "skip_startup_pipeline_hold": true,
                "mip_lod_bias": 0.59538245,
                "data_root": data_dir.to_string_lossy(),
                "preset": "Custom"
            })
            .to_string(),
        )
        .unwrap();

        assert!(migrate_existing_launcher_config(&tmp));
        let v1: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
        assert_eq!(v1["skip_startup_pipeline_hold"], false);
        assert_eq!(v1["mip_lod_bias"], -1.5);
        assert_eq!(v1["config_revision"], 2);
        assert_eq!(v1["preset"], "Custom");

        let ini_after = std::fs::read_to_string(&ini_path).unwrap();
        assert!(ini_after.contains("manual_mip_bias = default"), "{ini_after}");
        assert!(ini_after.contains("decoration_resolution_shift = default"), "{ini_after}");
        assert!(ini_after.contains("max_tex_upgrades_per_frame = default"), "{ini_after}");

        // Second pass leaves a user override on revision 2+ untouched.
        std::fs::write(
            &cfg_path,
            r#"{"skip_startup_pipeline_hold": true, "mip_lod_bias": 0.5, "config_revision": 2}"#,
        )
        .unwrap();
        assert!(!migrate_existing_launcher_config(&tmp));
        let v2: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
        assert_eq!(v2["skip_startup_pipeline_hold"], true);
        assert_eq!(v2["mip_lod_bias"], 0.5);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cleanup_legacy_runtime_removes_stale_victory_exe_when_runtime_present() {
        let tmp = std::env::temp_dir().join(format!("mivc_inst_clean_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        std::fs::write(tmp.join("MiamiViceRuntime.exe"), b"new").unwrap();
        std::fs::write(tmp.join("victory.exe"), b"old").unwrap();

        cleanup_legacy_runtime(&tmp);
        assert!(tmp.join("MiamiViceRuntime.exe").is_file());
        assert!(!tmp.join("victory.exe").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn migrate_existing_launcher_config_clears_missing_dev_game_exe_only() {
        let tmp = std::env::temp_dir().join(format!("mivc_inst_path_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let cfg_path = tmp.join("miamivice_launcher.json");
        std::fs::write(
            &cfg_path,
            r#"{"config_revision": 2, "game_exe": "F:\\ggs\\videogame2\\game_scarlett_master.exe"}"#,
        )
        .unwrap();

        // Preserved if the file actually exists on disk (e.g. developer machine).
        assert!(!migrate_existing_launcher_config_with(&tmp, |_| true));
        let kept: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
        assert_eq!(kept["game_exe"], r"F:\ggs\videogame2\game_scarlett_master.exe");

        // Cleared on client PCs where that path does not exist.
        assert!(migrate_existing_launcher_config_with(&tmp, |_| false));
        let cleared: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
        assert_eq!(cleared["game_exe"], "");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
