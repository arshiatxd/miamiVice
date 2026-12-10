#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// --- Standalone GUI Uninstaller with Selective Cache Cleanup ---

use std::collections::BTreeSet;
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

#[cfg(has_embedded_icon)]
const ICON_ICO: &[u8] = include_bytes!("../assets/miamivice.ico");

#[cfg(has_embedded_logo)]
const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

#[cfg(has_embedded_fonts)]
const UI_REGULAR_TTF: &[u8] = include_bytes!("../assets/ui_regular.ttf");
#[cfg(has_embedded_fonts)]
const UI_BOLD_TTF: &[u8] = include_bytes!("../assets/ui_bold.ttf");

/// Current step in the uninstaller wizard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Confirm,
    Removing,
    Done,
}

/// Discovered cache, log, and user-data locations associated with an installation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct DiscoveredPaths {
    install_dir: PathBuf,
    cache_roots: Vec<PathBuf>,
    data_roots: Vec<PathBuf>,
    logs_dir: Option<PathBuf>,
    temp_update_dir: Option<PathBuf>,
}

/// Calculated byte sizes shown next to each optional cleanup checkbox.
#[derive(Debug, Clone, Default)]
struct SizeSummary {
    scanning: bool,
    shader_bytes: u64,
    dstorage_bytes: u64,
    logs_bytes: u64,
    data_bytes: u64,
}

/// Checkbox selections controlling which external caches and artifacts to delete.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UninstallOptions {
    delete_shader_cache: bool,
    delete_dstorage_cache: bool,
    delete_logs: bool,
    delete_data_dir: bool,
    remove_shortcuts_and_registry: bool,
}

impl Default for UninstallOptions {
    fn default() -> Self {
        Self {
            delete_shader_cache: false,
            delete_dstorage_cache: false,
            delete_logs: false,
            delete_data_dir: false,
            remove_shortcuts_and_registry: true,
        }
    }
}

/// Live uninstall progress and log lines shared with the background worker.
#[derive(Default)]
struct UninstallProgress {
    progress: f32,
    status: String,
    logs: Vec<String>,
    finished: bool,
    error: Option<String>,
    self_exe_to_delete: Option<PathBuf>,
}

/// Command-line flags for headless or pre-targeted uninstall runs.
#[derive(Debug, Default, PartialEq, Eq)]
struct CliOptions {
    silent: bool,
    dir: Option<PathBuf>,
    options: UninstallOptions,
}

struct UninstallerApp {
    step: Step,
    paths: DiscoveredPaths,
    options: UninstallOptions,
    sizes: Arc<Mutex<SizeSummary>>,
    progress: Arc<Mutex<UninstallProgress>>,
    logo_tex: Option<egui::TextureHandle>,
    self_delete_scheduled: bool,
}

fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Queries the `InstallLocation` value from the HKCU uninstall registry key.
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

/// Strips trailing slashes (preserving drive roots) and outer quotes from a path argument.
fn clean_cli_dir(raw: &str) -> PathBuf {
    let trimmed = raw
        .trim()
        .trim_matches('"')
        .trim_end_matches(['/', '\\']);
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        PathBuf::from(format!("{trimmed}\\"))
    } else if trimmed.is_empty() {
        PathBuf::from(raw.trim().trim_matches('"'))
    } else {
        PathBuf::from(trimmed)
    }
}

/// Parses optional silent and cache-deletion flags for scripted uninstalls.
fn parse_cli_options(args: impl IntoIterator<Item = impl AsRef<str>>) -> CliOptions {
    let mut out = CliOptions::default();
    let mut it = args.into_iter().skip(1);
    while let Some(arg) = it.next() {
        let s = arg.as_ref();
        if s.eq_ignore_ascii_case("--silent") || s.eq_ignore_ascii_case("/S") {
            out.silent = true;
        } else if s.eq_ignore_ascii_case("--delete-shaders") {
            out.options.delete_shader_cache = true;
        } else if s.eq_ignore_ascii_case("--delete-dstorage") {
            out.options.delete_dstorage_cache = true;
        } else if s.eq_ignore_ascii_case("--delete-logs") {
            out.options.delete_logs = true;
        } else if s.eq_ignore_ascii_case("--delete-data") {
            out.options.delete_data_dir = true;
        } else if s.eq_ignore_ascii_case("--delete-all-caches") {
            out.options.delete_shader_cache = true;
            out.options.delete_dstorage_cache = true;
            out.options.delete_logs = true;
        } else if s.eq_ignore_ascii_case("--keep-shortcuts") {
            out.options.remove_shortcuts_and_registry = false;
        } else if s.eq_ignore_ascii_case("--dir") {
            if let Some(val) = it.next() {
                let cleaned = clean_cli_dir(val.as_ref());
                if !cleaned.as_os_str().is_empty() {
                    out.dir = Some(cleaned);
                }
            }
        } else if let Some(val) = s
            .strip_prefix("--dir=")
            .or_else(|| s.strip_prefix("--DIR="))
        {
            let cleaned = clean_cli_dir(val);
            if !cleaned.as_os_str().is_empty() {
                out.dir = Some(cleaned);
            }
        }
    }
    out
}

/// Returns true when `dir` looks like a real install folder and not a dev workspace or drive root.
fn is_safe_install_dir(dir: &Path) -> bool {
    if dir.as_os_str().is_empty() || dir.parent().is_none() {
        return false;
    }
    for ancestor in dir.ancestors().take(3) {
        if ancestor.join("Cargo.toml").is_file() {
            return false;
        }
    }
    dir.join("MiamiVice.exe").is_file()
        || dir.join("MiamiViceRuntime.exe").is_file()
        || dir.join("victory.exe").is_file()
        || dir.join("MiamiViceUninstall.exe").is_file()
        || dir.join("miamivice_launcher.json").is_file()
}

/// Resolves the target installation directory from CLI override, running executable, or registry.
fn resolve_install_dir(cli_dir: Option<&Path>, current_exe: Option<&Path>) -> PathBuf {
    if let Some(dir) = cli_dir {
        return dir.to_path_buf();
    }
    if let Some(exe) = current_exe
        && let Some(parent) = exe.parent()
        && is_safe_install_dir(parent)
    {
        return parent.to_path_buf();
    }
    if let Some(reg_dir) = query_uninstall_install_location() {
        let p = clean_cli_dir(&reg_dir);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    if let Some(exe) = current_exe
        && let Some(parent) = exe.parent()
    {
        return parent.to_path_buf();
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
        .join("MiamiVice")
}

/// Inserts a non-empty path into `dest` deduplicated case-insensitively on Windows.
fn push_unique_path(dest: &mut Vec<PathBuf>, seen: &mut BTreeSet<String>, candidate: PathBuf) {
    let raw = candidate.to_string_lossy();
    let trimmed = raw.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return;
    }
    let norm = trimmed.to_ascii_lowercase();
    if seen.insert(norm) {
        dest.push(PathBuf::from(trimmed));
    }
}

/// Reads `cache_root` and `data_root` from `miamivice_launcher.json` when present.
fn read_launcher_json_roots(install_dir: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let cfg_path = install_dir.join("miamivice_launcher.json");
    let Ok(raw) = std::fs::read_to_string(&cfg_path) else {
        return (None, None);
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (None, None);
    };
    let pick = |key: &str| {
        val.get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    (pick("cache_root"), pick("data_root"))
}

/// Discovers the installation folder, configured/default cache roots, data roots, and log folders.
fn discover_paths(install_dir: &Path, local_app_data: Option<&Path>, temp_dir: Option<&Path>) -> DiscoveredPaths {
    let mut cache_roots = Vec::new();
    let mut cache_seen = BTreeSet::new();
    let mut data_roots = Vec::new();
    let mut data_seen = BTreeSet::new();

    let (json_cache, json_data) = read_launcher_json_roots(install_dir);
    let has_json_cache = json_cache.is_some();
    let has_json_data = json_data.is_some();
    if let Some(p) = json_cache {
        push_unique_path(&mut cache_roots, &mut cache_seen, p);
    }
    if let Some(p) = json_data {
        push_unique_path(&mut data_roots, &mut data_seen, p);
    }

    // Fallback scan on install drive root and C:\ only when config JSON lacks explicit paths.
    if !has_json_cache || !has_json_data {
        let mut probe_roots = vec![PathBuf::from(r"C:\")];
        if let Some(std::path::Component::Prefix(prefix)) = install_dir.components().next() {
            let mut drive = PathBuf::from(prefix.as_os_str());
            drive.push(std::path::MAIN_SEPARATOR_STR);
            if !drive.to_string_lossy().eq_ignore_ascii_case(r"C:\") {
                probe_roots.push(drive);
            }
        }
        for root in probe_roots {
            if !has_json_cache {
                let c = root.join("miamivice-cache");
                if c.is_dir() {
                    push_unique_path(&mut cache_roots, &mut cache_seen, c);
                }
            }
            if !has_json_data {
                let d = root.join("miamivice-data");
                if d.is_dir() {
                    push_unique_path(&mut data_roots, &mut data_seen, d);
                }
            }
        }
    }

    let logs_dir = local_app_data
        .clone()
        .map(|base| base.join("MiamiVice").join("logs"))
        .filter(|p| p.exists())
        .or_else(|| {
            local_app_data
                .map(|base| base.join("victory").join("logs"))
                .filter(|p| p.exists())
        });
    let temp_update_dir = temp_dir
        .map(|base| base.join("MiamiViceUpdate"))
        .filter(|p| p.exists());

    DiscoveredPaths {
        install_dir: install_dir.to_path_buf(),
        cache_roots,
        data_roots,
        logs_dir,
        temp_update_dir,
    }
}

/// Returns candidate vendor directories under each cache root (`nvidia`, `amd`, and the root itself).
fn vendor_cache_dirs(cache_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in cache_roots {
        out.push(root.join("nvidia"));
        out.push(root.join("amd"));
        out.push(root.clone());
    }
    out
}

const SHADER_ENTRIES: &[&str] = &["pipelines", "shaders", "images", "failed_shaders.txt"];
const DSTORAGE_ENTRIES: &[&str] = &[
    "dstorage",
    "textures",
    "dstorage_toc.bin",
    "io-trace.bin",
    "hdd-layout",
    "load-prefetch.bin",
    "load-times.txt",
    "ssd-shaders",
    "zlib-reads.bin",
    "zlib-reads.txt",
];

fn entry_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_file() {
                total += entry.metadata().map(|m| m.len()).unwrap_or(0);
            } else if ft.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    total
}

fn sum_cache_group_bytes(cache_roots: &[PathBuf], names: &[&str]) -> u64 {
    let mut seen = BTreeSet::new();
    let mut total = 0u64;
    for base in vendor_cache_dirs(cache_roots) {
        for name in names {
            let candidate = base.join(name);
            let key = candidate.to_string_lossy().to_ascii_lowercase();
            if candidate.exists() && seen.insert(key) {
                total += entry_size(&candidate);
            }
        }
    }
    total
}

fn compute_sizes(paths: &DiscoveredPaths) -> SizeSummary {
    let shader_bytes = sum_cache_group_bytes(&paths.cache_roots, SHADER_ENTRIES);
    let dstorage_bytes = sum_cache_group_bytes(&paths.cache_roots, DSTORAGE_ENTRIES);
    let logs_bytes = paths.logs_dir.as_deref().map(entry_size).unwrap_or(0)
        + paths.temp_update_dir.as_deref().map(entry_size).unwrap_or(0);
    let data_bytes = paths.data_roots.iter().map(|p| entry_size(p)).sum();
    SizeSummary {
        scanning: false,
        shader_bytes,
        dstorage_bytes,
        logs_bytes,
        data_bytes,
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return "0 MB".into();
    }
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        format!("{gb:.2} GB")
    } else {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        if mb >= 1.0 {
            format!("{mb:.1} MB")
        } else {
            let kb = (bytes as f64 / 1024.0).max(1.0);
            format!("{kb:.0} KB")
        }
    }
}

fn remove_path_if_exists(path: &Path) -> std::io::Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path)?;
    } else {
        std::fs::remove_file(path)?;
    }
    Ok(true)
}

fn remove_dir_if_empty(dir: &Path) {
    if dir.is_dir()
        && std::fs::read_dir(dir)
            .map(|mut rd| rd.next().is_none())
            .unwrap_or(false)
    {
        let _ = std::fs::remove_dir(dir);
    }
}

fn remove_cache_group(cache_roots: &[PathBuf], names: &[&str]) -> usize {
    let mut removed = 0usize;
    for base in vendor_cache_dirs(cache_roots) {
        for name in names {
            let target = base.join(name);
            if matches!(remove_path_if_exists(&target), Ok(true)) {
                removed += 1;
            }
        }
    }
    for root in cache_roots {
        remove_dir_if_empty(&root.join("nvidia"));
        remove_dir_if_empty(&root.join("amd"));
        remove_dir_if_empty(root);
    }
    removed
}

/// Stops running MiamiVice processes so files in `install_dir` can be deleted.
fn stop_running_processes() {
    #[cfg(windows)]
    for image in [
        "MiamiVice.exe",
        "MiamiViceRuntime.exe",
        "MiamiViceRuntime-diag.exe",
        "victory.exe",
        "victory-diag.exe",
    ] {
        let mut cmd = Command::new("taskkill.exe");
        cmd.args(["/F", "/IM", image]);
        hide_window(&mut cmd);
        let _ = cmd.output();
    }
    std::thread::sleep(std::time::Duration::from_millis(250));
}

/// Removes Desktop / Start Menu shortcuts and the HKCU Installed Apps registry entry.
fn remove_windows_integration() {
    #[cfg(windows)]
    {
        let ps = "\
            $desk=[Environment]::GetFolderPath('Desktop') + '\\MiamiVice.lnk'; \
            if (Test-Path -LiteralPath $desk) { Remove-Item -LiteralPath $desk -Force -ErrorAction SilentlyContinue }; \
            $sm=[Environment]::GetFolderPath('Programs') + '\\MiamiVice'; \
            if (Test-Path -LiteralPath $sm) { Remove-Item -LiteralPath $sm -Recurse -Force -ErrorAction SilentlyContinue }";
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps]);
        hide_window(&mut cmd);
        let _ = cmd.output();

        let mut reg = Command::new("reg.exe");
        reg.args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\MiamiVice",
            "/f",
        ]);
        hide_window(&mut reg);
        let _ = reg.output();
    }
}

const KNOWN_INSTALL_FILES: &[&str] = &[
    "MiamiVice.exe",
    "MiamiViceRuntime.exe",
    "MiamiViceRuntime-diag.exe",
    "victory.exe",
    "victory-diag.exe",
    "Get-AMD-FSR.cmd",
    "Get-NVIDIA-DLSS.cmd",
    "LICENSE",
    "README.md",
    "miamivice.ico",
    "msvcp140.dll",
    "vcruntime140.dll",
    "vcruntime140_1.dll",
    "uninstall.cmd",
    "miamivice_launcher.json",
    "controls.ini",
    "miamivice-settings.txt",
    "victory-settings.txt",
    "menu-overrides.txt",
];

const KNOWN_INSTALL_DIRS: &[&str] = &[
    "D3D12",
    "scripts",
    "shader-replace",
    "nvidia-sdk",
    "amd-sdk",
];

/// Removes MiamiVice runtime, launcher, and config files in `install_dir`, keeping unrelated files.
fn clean_install_dir_files(install_dir: &Path, self_exe: Option<&Path>) -> usize {
    if !is_safe_install_dir(install_dir) {
        return 0;
    }
    let self_name = self_exe
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_ascii_lowercase());
    let mut removed = 0usize;

    for name in KNOWN_INSTALL_DIRS {
        let path = install_dir.join(name);
        if matches!(remove_path_if_exists(&path), Ok(true)) {
            removed += 1;
        }
    }
    for name in KNOWN_INSTALL_FILES {
        if self_name
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case(name))
        {
            continue;
        }
        let path = install_dir.join(name);
        if matches!(remove_path_if_exists(&path), Ok(true)) {
            removed += 1;
        }
    }
    removed
}

/// Schedules deletion of the running `MiamiViceUninstall.exe` and its parent folder if empty.
fn schedule_self_delete(self_exe: &Path, install_dir: &Path) {
    #[cfg(windows)]
    {
        if !is_safe_install_dir(install_dir) {
            return;
        }
        let vc1 = install_dir.join("vcruntime140.dll");
        let vc2 = install_dir.join("vcruntime140_1.dll");
        let vc3 = install_dir.join("msvcp140.dll");
        // Use raw_arg with cmd /S /C so inner double quotes are not backslash-escaped by Rust's argv encoder.
        let inner = format!(
            "ping 127.0.0.1 -n 3 >nul & del /F /Q \"{}\" \"{}\" \"{}\" \"{}\" >nul 2>&1 & rmdir \"{}\" >nul 2>&1",
            self_exe.display(),
            vc1.display(),
            vc2.display(),
            vc3.display(),
            install_dir.display(),
        );
        let mut cmd = Command::new("cmd.exe");
        cmd.raw_arg(format!("/S /C \"{inner}\""));
        hide_window(&mut cmd);
        let _ = cmd.spawn();
    }
    #[cfg(not(windows))]
    let _ = (self_exe, install_dir);
}

fn execute_uninstall(
    paths: DiscoveredPaths,
    options: UninstallOptions,
    current_exe: Option<PathBuf>,
    state: Option<Arc<Mutex<UninstallProgress>>>,
    stop_procs_and_reg: bool,
) -> Result<(), String> {
    let push = |p: f32, msg: &str| {
        if let Some(st) = &state
            && let Ok(mut g) = st.lock()
        {
            g.progress = p;
            g.status = msg.to_owned();
            g.logs.push(msg.to_owned());
        }
    };

    if stop_procs_and_reg {
        push(0.10, "Stopping running MiamiVice processes...");
        stop_running_processes();
    }

    if options.remove_shortcuts_and_registry {
        push(0.24, "Removing shortcuts and Windows Installed Apps entry...");
        if stop_procs_and_reg {
            remove_windows_integration();
        }
    }

    if options.delete_shader_cache {
        push(0.42, "Deleting compiled shader and PSO pipeline caches...");
        let n = remove_cache_group(&paths.cache_roots, SHADER_ENTRIES);
        push(0.48, &format!("Removed {n} shader/pipeline cache item(s)."));
    }

    if options.delete_dstorage_cache {
        push(0.60, "Deleting DirectStorage HDD and texture cache...");
        let n = remove_cache_group(&paths.cache_roots, DSTORAGE_ENTRIES);
        push(0.65, &format!("Removed {n} DirectStorage cache item(s)."));
    }

    if options.delete_logs {
        push(0.75, "Deleting runtime logs and updater temp files...");
        if let Some(dir) = &paths.logs_dir {
            let _ = remove_path_if_exists(dir);
            if let Some(parent) = dir.parent() {
                remove_dir_if_empty(parent);
            }
        }
        if let Some(dir) = &paths.temp_update_dir {
            let _ = remove_path_if_exists(dir);
        }
    }

    if options.delete_data_dir {
        push(0.84, "Deleting save games and runtime data folder...");
        for dir in &paths.data_roots {
            let _ = remove_path_if_exists(dir);
        }
    }

    push(0.92, "Removing launcher and runtime installation files...");
    let safe_dir = is_safe_install_dir(&paths.install_dir);
    if !safe_dir {
        push(
            0.96,
            "Skipped install folder deletion (path is not a standalone install directory).",
        );
    } else {
        let removed_count = clean_install_dir_files(&paths.install_dir, current_exe.as_deref());
        push(
            0.96,
            &format!("Removed {removed_count} item(s) from install folder."),
        );
    }

    let self_to_clean = current_exe.filter(|p| {
        safe_dir
            && p.parent().is_some_and(|par| {
                par.to_string_lossy()
                    .eq_ignore_ascii_case(&paths.install_dir.to_string_lossy())
            })
            && p.file_name().is_some_and(|n| {
                n.to_string_lossy()
                    .eq_ignore_ascii_case("MiamiViceUninstall.exe")
            })
    });

    if let Some(st) = &state
        && let Ok(mut g) = st.lock()
    {
        g.progress = 1.0;
        g.status = "MiamiVice uninstall complete.".to_owned();
        g.logs.push("MiamiVice has been uninstalled.".to_owned());
        g.finished = true;
        g.self_exe_to_delete = self_to_clean;
    } else if let Some(self_exe) = self_to_clean {
        schedule_self_delete(&self_exe, &paths.install_dir);
    }

    Ok(())
}

impl UninstallerApp {
    fn new(cc: &eframe::CreationContext<'_>, paths: DiscoveredPaths, options: UninstallOptions) -> Self {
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
        let bg = Color32::from_rgb(29, 14, 52);
        let card = Color32::from_rgb(46, 21, 77);
        let border = Color32::from_rgb(123, 46, 145);
        visuals.panel_fill = bg;
        visuals.window_fill = card;
        visuals.widgets.noninteractive.bg_fill = card;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, border);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(63, 27, 98);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(92, 42, 138);
        visuals.widgets.active.bg_fill = Color32::from_rgb(243, 90, 120);
        cc.egui_ctx.set_visuals(visuals);

        #[cfg(has_embedded_logo)]
        let logo_tex = image::load_from_memory(LOGO_PNG).ok().map(|im| {
            let rgba = im.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            cc.egui_ctx.load_texture(
                "mv_uninstall_logo",
                egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()),
                egui::TextureOptions::LINEAR,
            )
        });
        #[cfg(not(has_embedded_logo))]
        let logo_tex = None;

        let sizes = Arc::new(Mutex::new(SizeSummary {
            scanning: true,
            ..Default::default()
        }));
        let scan_paths = paths.clone();
        let scan_sizes = Arc::clone(&sizes);
        let ctx_clone = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            let computed = compute_sizes(&scan_paths);
            if let Ok(mut g) = scan_sizes.lock() {
                *g = computed;
            }
            ctx_clone.request_repaint();
        });

        Self {
            step: Step::Confirm,
            paths,
            options,
            sizes,
            progress: Arc::new(Mutex::new(UninstallProgress::default())),
            logo_tex,
            self_delete_scheduled: false,
        }
    }

    fn trigger_self_delete_once(&mut self) {
        if self.self_delete_scheduled {
            return;
        }
        let target = self
            .progress
            .lock()
            .ok()
            .and_then(|g| g.self_exe_to_delete.clone());
        if let Some(exe) = target {
            self.self_delete_scheduled = true;
            schedule_self_delete(&exe, &self.paths.install_dir);
        }
    }
}

impl eframe::App for UninstallerApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.trigger_self_delete_once();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let bg = Color32::from_rgb(29, 14, 52);
        let card = Color32::from_rgb(46, 21, 77);
        let border = Color32::from_rgb(123, 46, 145);
        let accent = Color32::from_rgb(243, 90, 120);
        let cyan = Color32::from_rgb(0, 240, 255);
        let peach = Color32::from_rgb(255, 184, 107);
        let text = Color32::from_rgb(246, 234, 248);
        let muted = Color32::from_rgb(209, 177, 219);

        if self.step == Step::Removing {
            let done = self
                .progress
                .lock()
                .map(|g| g.finished)
                .unwrap_or(false);
            if done {
                self.step = Step::Done;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }

        egui::TopBottomPanel::bottom("uninstall_footer")
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(33, 15, 58))
                    .inner_margin(Margin::symmetric(20, 12))
                    .stroke(Stroke::new(1.0_f32, border)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("MiamiVice Uninstaller v{APP_VERSION}"))
                            .size(11.5)
                            .color(muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        match self.step {
                            Step::Confirm => {
                                if ui
                                    .add_sized(
                                        Vec2::new(124.0, 32.0),
                                        egui::Button::new(
                                            RichText::new("Uninstall").strong().color(text),
                                        )
                                        .fill(accent)
                                        .corner_radius(CornerRadius::same(7)),
                                    )
                                    .clicked()
                                {
                                    self.step = Step::Removing;
                                    let paths = self.paths.clone();
                                    let opts = self.options.clone();
                                    let cur_exe = std::env::current_exe().ok();
                                    let st = Arc::clone(&self.progress);
                                    std::thread::spawn(move || {
                                        if let Err(e) =
                                            execute_uninstall(paths, opts, cur_exe, Some(st.clone()), true)
                                            && let Ok(mut g) = st.lock()
                                        {
                                            g.error = Some(e.clone());
                                            g.status = e;
                                            g.finished = true;
                                        }
                                    });
                                }
                                ui.add_space(8.0);
                                if ui
                                    .add_sized(
                                        Vec2::new(92.0, 32.0),
                                        egui::Button::new("Cancel")
                                            .corner_radius(CornerRadius::same(7)),
                                    )
                                    .clicked()
                                {
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                            }
                            Step::Removing => {
                                ui.label(RichText::new("Removing files...").color(muted));
                            }
                            Step::Done => {
                                if ui
                                    .add_sized(
                                        Vec2::new(112.0, 32.0),
                                        egui::Button::new(
                                            RichText::new("Close").strong().color(text),
                                        )
                                        .fill(accent)
                                        .corner_radius(CornerRadius::same(7)),
                                    )
                                    .clicked()
                                {
                                    self.trigger_self_delete_once();
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                            }
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(bg)
                    .inner_margin(Margin::symmetric(22, 16)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.logo_tex {
                        ui.add(
                            egui::Image::from_texture(tex)
                                .fit_to_exact_size(Vec2::new(170.0, 48.0)),
                        );
                    } else {
                        ui.label(
                            RichText::new("MiamiVice")
                                .size(24.0)
                                .strong()
                                .color(text),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new("UNINSTALLER")
                                .size(11.5)
                                .strong()
                                .color(peach),
                        );
                    });
                });
                ui.add_space(10.0);

                let frame = egui::Frame::new()
                    .fill(card)
                    .corner_radius(CornerRadius::same(10))
                    .stroke(Stroke::new(1.0_f32, border))
                    .inner_margin(Margin::same(16));

                frame.show(ui, |ui| {
                    ui.set_min_size(Vec2::new(500.0, 286.0));
                    match self.step {
                        Step::Confirm => {
                            let sz = self.sizes.lock().map(|g| g.clone()).unwrap_or_default();
                            let size_label = |bytes: u64| {
                                if sz.scanning {
                                    "scanning...".to_owned()
                                } else {
                                    format_bytes(bytes)
                                }
                            };

                            ui.label(
                                RichText::new("Uninstall MiamiVice & Optional Cache Cleanup")
                                    .size(16.0)
                                    .strong()
                                    .color(cyan),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!(
                                    "Install folder: {}",
                                    self.paths.install_dir.display()
                                ))
                                .size(12.0)
                                .color(muted),
                            );
                            if !is_safe_install_dir(&self.paths.install_dir) {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(
                                        "Note: This looks like a source/dev directory; core files will not be deleted.",
                                    )
                                    .size(11.5)
                                    .color(peach),
                                );
                            }
                            ui.add_space(10.0);

                            ui.checkbox(
                                &mut self.options.remove_shortcuts_and_registry,
                                "Remove Desktop & Start Menu shortcuts and Windows Installed Apps entry",
                            );
                            ui.add_space(6.0);

                            let cache_hint = if self.paths.cache_roots.is_empty() {
                                "no cache folder detected".to_owned()
                            } else {
                                self.paths
                                    .cache_roots
                                    .iter()
                                    .map(|p| p.display().to_string())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            };

                            ui.checkbox(
                                &mut self.options.delete_shader_cache,
                                format!(
                                    "Delete compiled shader & PSO pipeline caches ({})",
                                    size_label(sz.shader_bytes)
                                ),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "   Deletes shaders/, pipelines/, and images/ in {cache_hint}. Keep unchecked to avoid shader rebuilds on reinstall."
                                ))
                                .size(11.0)
                                .color(muted),
                            );
                            ui.add_space(4.0);

                            ui.checkbox(
                                &mut self.options.delete_dstorage_cache,
                                format!(
                                    "Delete DirectStorage HDD / decoded texture cache ({})",
                                    size_label(sz.dstorage_bytes)
                                ),
                            );
                            ui.label(
                                RichText::new(
                                    "   Deletes dstorage/ and textures/ decoded asset caches. Keep unchecked to preserve warm load speed.",
                                )
                                .size(11.0)
                                .color(muted),
                            );
                            ui.add_space(4.0);

                            ui.checkbox(
                                &mut self.options.delete_logs,
                                format!(
                                    "Delete runtime logs and temporary updater files ({})",
                                    size_label(sz.logs_bytes)
                                ),
                            );
                            ui.add_space(4.0);

                            let data_hint = if self.paths.data_roots.is_empty() {
                                "no data folder detected".to_owned()
                            } else {
                                self.paths
                                    .data_roots
                                    .iter()
                                    .map(|p| p.display().to_string())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            };
                            ui.checkbox(
                                &mut self.options.delete_data_dir,
                                format!(
                                    "Delete runtime data & save games folder ({})",
                                    size_label(sz.data_bytes)
                                ),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "   WARNING: Includes save games & settings.ini in {data_hint}."
                                ))
                                .size(11.0)
                                .color(peach),
                            );
                        }
                        Step::Removing => {
                            let (prog, status, logs, err) = {
                                let g = self.progress.lock().unwrap_or_else(|e| e.into_inner());
                                (g.progress, g.status.clone(), g.logs.clone(), g.error.clone())
                            };
                            ui.label(
                                RichText::new(if err.is_some() {
                                    "Uninstall Completed with Warnings"
                                } else {
                                    "Uninstalling MiamiVice..."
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
                                .max_height(155.0)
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
                                RichText::new("Uninstall Complete")
                                    .size(16.0)
                                    .strong()
                                    .color(cyan),
                            );
                            ui.add_space(8.0);
                            ui.label(format!(
                                "MiamiVice has been removed from:\n{}",
                                self.paths.install_dir.display()
                            ));
                            ui.add_space(10.0);
                            let mut kept = Vec::new();
                            if !self.options.delete_shader_cache {
                                kept.push("shader/pipeline caches");
                            }
                            if !self.options.delete_dstorage_cache {
                                kept.push("DirectStorage texture cache");
                            }
                            if !self.options.delete_data_dir {
                                kept.push("save games & runtime data");
                            }
                            if !kept.is_empty() {
                                ui.label(
                                    RichText::new(format!("Preserved: {}", kept.join(", ")))
                                        .size(12.0)
                                        .color(muted),
                                );
                            }
                        }
                    }
                });
            });
    }
}

fn main() -> eframe::Result<()> {
    let cli = parse_cli_options(std::env::args());
    let cur_exe = std::env::current_exe().ok();
    let install_dir = resolve_install_dir(cli.dir.as_deref(), cur_exe.as_deref());
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let temp_dir = Some(std::env::temp_dir());
    let paths = discover_paths(&install_dir, local_app_data.as_deref(), temp_dir.as_deref());

    if cli.silent {
        let _ = execute_uninstall(paths, cli.options, cur_exe, None, true);
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([580.0, 480.0])
        .with_resizable(false)
        .with_title(format!("Uninstall MiamiVice v{APP_VERSION}"));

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

    let opts = cli.options;
    let native_opts = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Uninstall MiamiVice",
        native_opts,
        Box::new(move |cc| Ok(Box::new(UninstallerApp::new(cc, paths, opts)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "mv_uninstall_test_{label}_{}_{nanos}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn default_options_preserve_all_caches_and_saves() {
        let opts = UninstallOptions::default();
        assert!(!opts.delete_shader_cache);
        assert!(!opts.delete_dstorage_cache);
        assert!(!opts.delete_logs);
        assert!(!opts.delete_data_dir);
        assert!(opts.remove_shortcuts_and_registry);
    }

    #[test]
    fn parse_cli_options_parses_flags_and_dir() {
        let parsed = parse_cli_options([
            "MiamiViceUninstall.exe",
            "--silent",
            "--delete-shaders",
            "--delete-dstorage",
            "--delete-logs",
            "--keep-shortcuts",
            "--dir",
            r"F:\MiamiVice\",
        ]);
        assert!(parsed.silent);
        assert_eq!(parsed.dir, Some(PathBuf::from(r"F:\MiamiVice")));
        assert!(parsed.options.delete_shader_cache);
        assert!(parsed.options.delete_dstorage_cache);
        assert!(parsed.options.delete_logs);
        assert!(!parsed.options.delete_data_dir);
        assert!(!parsed.options.remove_shortcuts_and_registry);
    }

    #[test]
    fn selective_uninstall_deletes_only_checked_caches_and_preserves_saves() {
        let root = make_temp_dir("selective");
        let install_dir = root.join("MiamiVice");
        let cache_root = root.join("cache");
        let nv_cache = cache_root.join("nvidia");
        let data_root = root.join("data");
        let logs_dir = root.join("logs");

        std::fs::create_dir_all(install_dir.join("scripts")).unwrap();
        std::fs::write(install_dir.join("MiamiVice.exe"), b"exe").unwrap();
        std::fs::write(install_dir.join("MiamiViceRuntime.exe"), b"rt").unwrap();
        std::fs::write(install_dir.join("user_unrelated.txt"), b"keep").unwrap();

        std::fs::create_dir_all(nv_cache.join("pipelines")).unwrap();
        std::fs::create_dir_all(nv_cache.join("shaders")).unwrap();
        std::fs::create_dir_all(nv_cache.join("dstorage")).unwrap();
        std::fs::write(nv_cache.join("pipelines").join("p.bin"), vec![1u8; 32]).unwrap();
        std::fs::write(nv_cache.join("shaders").join("s.bin"), vec![2u8; 64]).unwrap();
        std::fs::write(nv_cache.join("dstorage").join("d.bin"), vec![3u8; 128]).unwrap();

        std::fs::create_dir_all(data_root.join("7952987A").join("saves")).unwrap();
        std::fs::write(data_root.join("7952987A").join("saves").join("save.dat"), b"save").unwrap();
        std::fs::create_dir_all(&logs_dir).unwrap();
        std::fs::write(logs_dir.join("miamivice.log"), b"log").unwrap();

        std::fs::write(
            install_dir.join("miamivice_launcher.json"),
            serde_json::json!({
                "cache_root": cache_root,
                "data_root": data_root,
            })
            .to_string(),
        )
        .unwrap();

        let paths = discover_paths(&install_dir, None, None);
        assert_eq!(paths.cache_roots[0], cache_root);
        assert_eq!(paths.data_roots[0], data_root);
        let paths = DiscoveredPaths {
            logs_dir: Some(logs_dir.clone()),
            ..paths
        };

        let sizes = compute_sizes(&paths);
        assert_eq!(sizes.shader_bytes, 96);
        assert_eq!(sizes.dstorage_bytes, 128);
        assert_eq!(sizes.logs_bytes, 3);
        assert_eq!(sizes.data_bytes, 4);

        let opts = UninstallOptions {
            delete_shader_cache: true,
            delete_dstorage_cache: false,
            delete_logs: true,
            delete_data_dir: false,
            remove_shortcuts_and_registry: false,
        };
        execute_uninstall(paths, opts, None, None, false).unwrap();

        // Install files gone, unrelated user file intact.
        assert!(!install_dir.join("MiamiVice.exe").exists());
        assert!(!install_dir.join("MiamiViceRuntime.exe").exists());
        assert!(!install_dir.join("scripts").exists());
        assert!(install_dir.join("user_unrelated.txt").is_file());

        // Shader cache & logs removed; DirectStorage cache & save data preserved.
        assert!(!nv_cache.join("pipelines").exists());
        assert!(!nv_cache.join("shaders").exists());
        assert!(!logs_dir.exists());
        assert!(nv_cache.join("dstorage").join("d.bin").is_file());
        assert!(data_root.join("7952987A").join("saves").join("save.dat").is_file());

        let _ = std::fs::remove_dir_all(&root);
    }
}
