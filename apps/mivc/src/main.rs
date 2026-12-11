//! `MiamiVice`: the command-line front end.
//!
//! Every command reads the user's own files and writes only to stdout or to
//! the user's cache directory (outside the repository).

mod advisor;
mod agility;
mod census;
mod copyback;
mod heap_events;
mod hooks;
mod host_name;
mod hud_virtual;
mod inspect;
mod mips;
mod mods;
#[cfg(windows)]
mod nvprofile;
mod pieces;
mod run;
mod savetool;
mod scripthook_host;
mod shader;
mod subrender;
mod translate;
mod ziplogs;

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};

/// The process's allocator: mimalloc v3 (3.3.2, as the `mimalloc` crate
/// bundles it with its default features), whose per-thread heaps keep the
/// translation workers and the recording threads from queueing on the
/// system heap's locks. It replaces no `malloc`: only what goes through
/// Rust's global allocator comes from mimalloc (ours, and the blocks
/// `XMemAllocDefault` takes with `std::alloc::alloc`), while the title's
/// CRT `malloc`, `XMemVirtualAlloc`, the graphics runtime and the driver
/// keep the system's heaps and `VirtualAlloc`, and no block is freed by an
/// allocator other than its own. Its memory comes from `VirtualAlloc` with
/// no fixed address, only a hint from 2 TiB up that falls back to an
/// address the OS picks when that range is taken, so its blocks normally
/// lie above 2^40 as the system heap's do: the same exposure, not a
/// guarantee. Freed pages are scheduled for decommit once
/// `MIMALLOC_PURGE_DELAY` (1000 ms by default) has passed, and that expiry
/// is checked while the allocator runs or collects, so idle time alone
/// does not promise the memory back.
#[cfg(not(feature = "diagnostics"))]
#[global_allocator]
static HEAP: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// In diagnostics builds every block of ours is counted on its way to
/// mimalloc (`mivc_gpu` `copystat`'s memory lines). Only this binary's own
/// `diagnostics` feature selects it: other binaries and the tests, and a
/// build that turns on just `mivc-gpu/diagnostics` (feature unification
/// included), leave their allocator uncounted and those counters at zero.
#[cfg(feature = "diagnostics")]
#[global_allocator]
static HEAP: mivc_gpu::Counting<mimalloc::MiMalloc> = mivc_gpu::Counting(mimalloc::MiMalloc);

#[derive(Parser)]
#[command(
    name = "MiamiViceRuntime",
    version,
    about = "Run an Xbox Series title natively on Windows"
)]
struct Cli {
    /// Display language (e.g. en, de, fr, es, pl, pt-BR, tr, zh-CN, zh-TW, auto).
    #[arg(long, global = true, value_name = "TAG")]
    lang: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Summarise one PE image: headers, sections, imports, TLS, build id.
    Inspect {
        file: PathBuf,
        /// List every imported function.
        #[arg(long)]
        imports: bool,
        /// List every exported function.
        #[arg(long)]
        exports: bool,
    },
    /// Aggregate the imports of every PE image under the given paths and
    /// show which ones our runtime covers. Defaults to the game directory
    /// (`MIVC_GAME_DIR`).
    Census {
        paths: Vec<PathBuf>,
        /// Do not count host pass-through as covered.
        #[arg(long)]
        strict: bool,
        /// List every missing `dll!function`, most used first.
        #[arg(long)]
        missing: bool,
    },
    /// List the `dll!export` pairs an import library describes.
    LibExports {
        lib: PathBuf,
        /// List every export, not just per-DLL counts.
        #[arg(long)]
        list: bool,
    },
    /// Find shader containers in files or directories (also inside engine
    /// archives, if uncompressed) and report their layout.
    ShaderInfo {
        paths: Vec<PathBuf>,
        /// Print one line per container found.
        #[arg(long)]
        verbose: bool,
        /// Also list the decoded native instructions (implies --verbose).
        #[arg(long)]
        disasm: bool,
    },
    /// Run every shader found (containers, SGD5 files) through the
    /// translator and report what it cannot handle yet.
    Translate {
        paths: Vec<PathBuf>,
        /// Check emitted DXIL with dxil.dll's validator (`MIVC_DXIL`,
        /// else the newest Windows SDK's).
        #[arg(long)]
        validate: bool,
        /// Also create a host D3D12 pipeline for each emitted shader.
        #[arg(long)]
        pipelines: bool,
        /// Print one line per program and outcome.
        #[arg(long)]
        list: bool,
        /// Worker threads (default: every logical core).
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Translate every shader found into the disk shader cache.
    Shaders {
        paths: Vec<PathBuf>,
        /// Worker threads (default: every logical core).
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Pre-warm host PSO pipeline blobs for the configured title.
    #[cfg(windows)]
    Warm {
        /// Worker threads (`MIVC_PRELOAD_THREADS` / `LARP_PRELOAD_THREADS`).
        #[arg(long)]
        jobs: Option<usize>,
        /// Maximum pipelines to build in one pass.
        #[arg(long)]
        limit: Option<usize>,
        /// Rebuild existing pipeline blobs.
        #[arg(long)]
        again: bool,
        /// Only warm previously used pipelines.
        #[arg(long)]
        used: bool,
    },
    /// Prepare, map and bind a title executable; with --execute, run it.
    Run {
        exe: PathBuf,
        /// What unimplemented imports do when called.
        #[arg(long, value_enum, default_value_t = Unimplemented::Trap)]
        unimplemented: Unimplemented,
        /// Disable host pass-through (everything must be implemented by us).
        #[arg(long)]
        strict: bool,
        /// Actually start the title. Without it, stop after binding.
        #[arg(long)]
        execute: bool,
        /// The console model the title sees (device type, memory). Without
        /// it, the one chosen in the settings menu, else Series X.
        #[arg(long, value_enum)]
        console: Option<Console>,
        /// The title's budget for streamed memory (texture levels and
        /// geometry) in MB, in place of the one it sets for the console it
        /// sees: for a card with less memory than that console. Lower
        /// only; the title drops levels to fit.
        #[arg(long, value_name = "MB", value_parser = parse_budget_mb)]
        stream_budget: Option<u64>,
        /// The budget of the card's memory the layer goes by, in MB, in
        /// place of the system's where it is lower: for a card other
        /// programs share, or to run as a smaller card.
        #[arg(long, value_name = "MB", value_parser = parse_budget_mb)]
        card_budget: Option<u64>,
        /// Arguments for the title, after `--` (it reads the whole command
        /// line; a title that relaunches itself passes some).
        #[arg(last = true)]
        title_args: Vec<String>,
    },
    /// Show the paths the environment gives (`MIVC_GAME_DIR`,
    /// `MIVC_CACHE_DIR`, `MIVC_DATA_DIR`) and check them.
    Config,
    /// Bundle the latest logs and settings into a `.zip` with the Windows
    /// username stripped out for safe bug reports.
    ZipLogs,
    /// Inspect or set NVIDIA's shader heap (driver setting `0x001ABC0F`) to
    /// 1024 or 2048 MiB to prevent `0x887A0005` Device Lost crashes.
    #[cfg(windows)]
    NvProfile {
        /// Set the shader heap to 1024 or 2048 MiB (requires Administrator).
        #[arg(long, value_name = "MB")]
        mb: Option<u32>,
        /// Remove the "MiamiVice" profile and its old name "Larp (shader heap)" (requires Administrator).
        #[arg(long)]
        remove: bool,
        /// Extra executable names to include alongside `MiamiViceRuntime.exe`.
        #[arg(long = "exe", value_name = "EXE")]
        exes: Vec<String>,
    },
    /// The HDD optimized layout: the last recorded load copied into one
    /// file in the cache, read front to back. `plan` shows the space it
    /// needs, `build` makes or resumes it, `verify` checks its hashes,
    /// `undo` deletes it. The game's files are never changed.
    HddLayout {
        #[arg(value_enum)]
        action: LayoutAction,
    },
    /// Unpacked archives: the zlib reads recorded for the given archives,
    /// inflated into `--out`, so a run with `MIVC_ZLIB_UNPACK_DIR` set to
    /// that folder reads them with no inflate. `--shaders` also copies
    /// shaders.rpf into the cache folder. `build` makes or updates them,
    /// `delete` removes them (all of them with no `--archive`), `status`
    /// rewrites the folder's status. The game's files are never changed.
    ZlibUnpack {
        #[arg(value_enum)]
        action: UnpackAction,
        /// The folder for the unpacked files.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
        /// An archive to unpack or delete (repeatable).
        #[arg(long = "archive", value_name = "RPF")]
        archives: Vec<PathBuf>,
        /// The game's shaders.rpf, to copy into (or remove from) the cache folder.
        #[arg(long, value_name = "RPF")]
        shaders: Option<PathBuf>,
    },
    /// Decrypt, verify, inspect, or edit ASAV story save files.
    SaveTool {
        #[command(subcommand)]
        action: savetool::SaveToolCmd,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Unimplemented {
    Trap,
    Zero,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Console {
    SeriesX,
    SeriesS,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum UnpackAction {
    Build,
    Delete,
    Status,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum LayoutAction {
    Plan,
    Build,
    Verify,
    Undo,
}

const MAX_BUDGET_MB: u64 = 1_048_576;

fn parse_budget_mb(value: &str) -> Result<u64, String> {
    let mb = value
        .parse::<u64>()
        .map_err(|_| format!("budget must be a positive integer in MB (1..={MAX_BUDGET_MB})"))?;
    if (1..=MAX_BUDGET_MB).contains(&mb) {
        Ok(mb)
    } else {
        Err(format!(
            "budget must be a positive integer in MB (1..={MAX_BUDGET_MB})"
        ))
    }
}

fn main() -> Result<()> {
    mivc_core::logging::init();
    mivc_tracy::thread_name("mivc-main");
    mivc_tracy::wait_for_profiler();
    let cli = Cli::parse();
    mivc_core::i18n::initialize(cli.lang.as_deref());
    match cli.command {
        Command::Inspect {
            file,
            imports,
            exports,
        } => inspect::run(&file, imports, exports),
        Command::Census {
            paths,
            strict,
            missing,
        } => census::run(paths, strict, missing),
        Command::LibExports { lib, list } => inspect::lib_exports(&lib, list),
        Command::ShaderInfo {
            paths,
            verbose,
            disasm,
        } => shader::run(paths, verbose || disasm, disasm),
        Command::Translate {
            paths,
            validate,
            pipelines,
            list,
            jobs,
        } => {
            // `LARP_VIEW_LIMIT=<null slot>`: translate as on a host whose view heap is capped
            // there, with the end of the title's slots that follows from it.
            if let Some(n) = view_limit_from_env(mivc_core::env("MIVC_VIEW_LIMIT").ok().as_deref()) {
                mivc_hle::translate_as_host(n);
            }
            translate::run(paths, validate, pipelines, list, jobs)
        }
        Command::Shaders { paths, jobs } => translate::precompile(paths, jobs),
        #[cfg(windows)]
        Command::Warm {
            jobs,
            limit: _,
            again: _,
            used: _,
        } => {
            let cfg = mivc_core::Config::load()?;
            let game = cfg
                .game_dir
                .context("GAME_DIR is not set for PSO warm-up")?;
            let title = game.join("game_scarlett_master.exe");
            anyhow::ensure!(title.is_file(), "title executable not found at {}", title.display());
            if let Some(j) = jobs {
                // SAFETY: single-threaded before spawning child process.
                unsafe { std::env::set_var("MIVC_PRELOAD_THREADS", j.to_string()) };
            }
            // SAFETY: single-threaded before spawning child process.
            unsafe { std::env::set_var("MIVC_PRELOAD", "1") };
            let exe = std::env::current_exe()?;
            let status = std::process::Command::new(exe)
                .args(["run", "--execute"])
                .arg(&title)
                .args(["--", "-skipToIIS"])
                .status()?;
            anyhow::ensure!(status.success(), "PSO warm-up exited with {status}");
            Ok(())
        }
        Command::Run {
            exe,
            unimplemented,
            strict,
            execute,
            console,
            stream_budget,
            card_budget,
            title_args,
        } => {
            // The start options chosen in the settings menu, where the
            // environment and the command line leave them.
            let (stream_budget, card_budget) = run::menu_choices(&exe, stream_budget, card_budget);
            if execute {
                // Before anything that can pull a mod in (see `host_name::apply`).
                let host = host_name::apply();
                advisor::check();
                mods::load_all(host);
            }
            run::run(
                &exe,
                unimplemented,
                strict,
                execute,
                console,
                stream_budget,
                card_budget,
                &title_args,
            )
        }
        Command::Config => show_config(),
        Command::ZipLogs => ziplogs::run(),
        #[cfg(windows)]
        Command::NvProfile { mb, remove, exes } => {
            let own = std::env::current_exe()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
            let names = nvprofile::exe_names(own.as_deref(), &exes);
            if remove {
                nvprofile::remove()
            } else if let Some(mb) = mb {
                nvprofile::install(mb, &names)
            } else {
                nvprofile::status(&names)
            }
        }
        Command::SaveTool { action } => savetool::run(action),
        Command::ZlibUnpack { action, out, archives, shaders } => {
            use mivc_hle::modules::dstorage::unpacked::{self, Action};
            let cfg = mivc_core::Config::load()?;
            let action = match action {
                UnpackAction::Build => Action::Build,
                UnpackAction::Delete => Action::Delete,
                UnpackAction::Status => Action::Status,
            };
            let summary = unpacked::run(
                &cfg.cache_dir,
                out.as_deref(),
                action,
                &archives,
                shaders.as_deref(),
                &mut |line| println!("{line}"),
            )
            .map_err(anyhow::Error::msg)?;
            println!("{summary}");
            Ok(())
        }
        Command::HddLayout { action } => {
            use mivc_hle::modules::dstorage::layout::{self, Action};
            let cfg = mivc_core::Config::load()?;
            let action = match action {
                LayoutAction::Plan => Action::Plan,
                LayoutAction::Build => Action::Build,
                LayoutAction::Verify => Action::Verify,
                LayoutAction::Undo => Action::Undo,
            };
            let summary = layout::run(&cfg.cache_dir, action, &mut |line| println!("{line}"))
                .map_err(anyhow::Error::msg)?;
            println!("{summary}");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_budget_mb, Cli};
    use clap::Parser;

    #[test]
    fn budget_parser_accepts_positive_values_without_shift_overflow() {
        assert_eq!(parse_budget_mb("1").unwrap(), 1);
        assert_eq!(parse_budget_mb("1048576").unwrap(), 1_048_576);
        assert!(parse_budget_mb("0").is_err());
        assert!(parse_budget_mb("1048577").is_err());
        assert!(parse_budget_mb("18446744073709551615").is_err());
    }

    #[test]
    fn run_budgets_reject_zero_and_values_above_one_tib() {
        for option in ["--stream-budget", "--card-budget"] {
            for value in ["0", "1048577"] {
                let parsed = Cli::try_parse_from(["MiamiViceRuntime", "run", "game.exe", option, value]);
                assert!(parsed.is_err(), "{option} {value} should be rejected");
            }
        }
        assert!(Cli::try_parse_from([
            "MiamiViceRuntime",
            "run",
            "game.exe",
            "--stream-budget",
            "1048576",
            "--card-budget",
            "1"
        ])
        .is_ok());
    }
}

fn show_config() -> Result<()> {
    let cfg = mivc_core::Config::load()?;
    let game = match &cfg.game_dir {
        Some(p) if p.exists() => format!("{}", p.display()),
        Some(p) => format!("{}  (does not exist)", p.display()),
        None => "(not set)".to_owned(),
    };
    let tag = mivc_core::i18n::language();
    let lang_name = mivc_core::i18n::language_name(tag).unwrap_or(tag);
    println!("language    : {tag} ({lang_name})");
    println!("game_dir    : {game}");
    println!("cache_dir   : {}", cfg.cache_dir.display());
    println!("data_dir    : {}", cfg.data_dir.display());
    for p in cfg.game_dir.iter().chain([&cfg.cache_dir, &cfg.data_dir]) {
        if let Err(e) = mivc_core::ensure_outside_repo(p) {
            println!("POLICY VIOLATION: {e}");
        }
    }
    Ok(())
}

/// Paths given on the command line, or the game directory (`MIVC_GAME_DIR`).
pub(crate) fn default_paths(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    if !paths.is_empty() {
        return Ok(paths);
    }
    let game = mivc_core::Config::load()?.game_dir;
    anyhow::ensure!(game.is_some(), "no paths given and MIVC_GAME_DIR is not set");
    Ok(game.into_iter().collect())
}

/// Parses the diagnostic null-slot override. Trim shell-added whitespace, as other MIVC switches do.
fn view_limit_from_env(value: Option<&str>) -> Option<u32> {
    value.and_then(|value| value.trim().parse().ok())
}

#[cfg(test)]
mod view_limit_tests {
    use super::view_limit_from_env;

    #[test]
    fn view_limit_accepts_shell_whitespace() {
        assert_eq!(view_limit_from_env(Some(" 1024 ")), Some(1024));
        assert_eq!(view_limit_from_env(Some("1024 ")), Some(1024));
        assert_eq!(view_limit_from_env(Some("\t1024\n")), Some(1024));
    }

    #[test]
    fn view_limit_ignores_missing_or_invalid_values() {
        for value in [None, Some(""), Some("   "), Some("abc"), Some("4294967296")] {
            assert_eq!(view_limit_from_env(value), None, "{value:?}");
        }
    }
}
