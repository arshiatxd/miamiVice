// --- External & built-in frame generation (DLSS-G / FSR-FG / DittoSR / MVFG) ---

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_NONE,
    D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET,
    D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATES, ID3D12CommandAllocator, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{DXGI_PRESENT_ALLOW_TEARING, IDXGISwapChain3};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW, SetEvent, SetWaitableTimer,
    TIMER_ALL_ACCESS, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::core::Interface;

use crate::dlss::{Map, Params, init_result_text, result_text, succeeded};
use crate::host::{Host, HostList, transition};
use crate::object::This;

/// `NVSDK_NGX_Feature_FrameGeneration`.
const NGX_FEATURE_FRAME_GENERATION: i32 = 11;

/// The most frames generated to one of the title's (up to 8x on MVFG).
const MOST_GENERATED: u32 = 7;

/// The state our input copies are in between the lists that use them.
const INPUT_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

/// Rest state of kept and generated picture textures.
const PICTURE_REST: D3D12_RESOURCE_STATES =
    D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_COPY_SOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0);

/// Rest state of copied overlay plane textures.
const OVER_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;

/// Evaluations that fail in a row before a generator is given up for the
/// run.
const FAILURES_TO_GIVE_UP: u32 = 8;

/// The frames FSR generates to one of the title's: the one between two of
/// them (`frame-interpolation.md`).
const FSR_MOST: u32 = 1;

/// What generates the frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generator {
    /// NVIDIA's, through NGX.
    Dlss,
    /// AMD's, through its FidelityFX runtime ([`crate::fsrfg`]).
    Fsr,
    /// The layer's own, from the title's motion vectors ([`crate::mvfg`]).
    Mvfg,
    /// DittoSR's, through its runtime, on the same path as AMD's.
    Ditto,
}

impl Generator {
    const ALL: [Generator; 4] = [Generator::Dlss, Generator::Fsr, Generator::Mvfg, Generator::Ditto];

    fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Generator::Dlss => "DLSS",
            Generator::Fsr => "FSR",
            Generator::Mvfg => "MVFG",
            Generator::Ditto => "DittoSR",
        }
    }

    /// The FidelityFX runtime of a generator on the FSR path.
    fn library(self) -> crate::ffx::Library {
        match self {
            Generator::Ditto => crate::ffx::Library::Ditto,
            _ => crate::ffx::Library::Amd,
        }
    }
}

/// The count last given to [`ask`].
static ASKED: AtomicU32 = AtomicU32::new(0);

/// The generator last given to [`ask_generator`]: 1 DLSS, 2 FSR, 3 MVFG,
/// 4 DittoSR, 0 the default.
static ASKED_GENERATOR: AtomicU32 = AtomicU32::new(0);

/// Hardware/driver max generated frames per generator (`crate::mfg` applies dynamically).
static OFFERED: [OnceLock<Result<u32, String>>; 4] = [const { OnceLock::new() }; 4];

/// The versions of FSR frame generation AMD's runtime offers on the card,
/// newest first; and the one it runs for the last context made.
static FSR_VERSIONS: OnceLock<Vec<String>> = OnceLock::new();
static FSR_RUNS: Mutex<Option<String>> = Mutex::new(None);

/// Why a generator was given up for the run, once it was.
static GAVE_UP: [OnceLock<String>; 4] = [const { OnceLock::new() }; 4];

/// Frame generation does without [`prepare`] only where the layer does not
/// answer the title's upscaler.
const NO_UPSCALER: &str =
    "the layer does not answer the title's upscaler, and the frame's depth and motion vectors come from its dispatch";

const NO_CAMERA_HOOK: &str = "no hook for this build (the title's viewport records): no camera";

/// `generator` can generate in this run.
fn can(generator: Generator) -> bool {
    GAVE_UP[generator.index()].get().is_none() && matches!(OFFERED[generator.index()].get(), Some(Ok(_)))
}

/// The most frames `generator` can generate to one of the title's, or why
/// it cannot in this run.
fn offered_by(generator: Generator) -> Result<u32, String> {
    if let Some(why) = GAVE_UP[generator.index()].get() {
        return Err(format!("given up for the rest of the run: {why}"));
    }
    let raw = OFFERED[generator.index()].get().cloned().unwrap_or_else(|| Err(NO_UPSCALER.to_owned()))?;
    Ok(match generator {
        Generator::Dlss => crate::mfg::effective_max_generated(raw).clamp(1, MOST_GENERATED),
        _ => raw,
    })
}

/// The generator [`ask_generator`] named; unless it named one, DLSS where it
/// can generate, else FSR where it can.
fn chosen() -> Generator {
    match ASKED_GENERATOR.load(Relaxed) {
        1 => Generator::Dlss,
        2 => Generator::Fsr,
        3 => Generator::Mvfg,
        4 => Generator::Ditto,
        _ if !can(Generator::Dlss) && can(Generator::Fsr) => Generator::Fsr,
        _ => Generator::Dlss,
    }
}

/// Selected generator and max generated count (`offered`).
pub fn offered() -> Result<(Generator, u32), String> {
    let generator = chosen();
    offered_by(generator).map(|most| (generator, most)).map_err(|why| {
        if ASKED_GENERATOR.load(Relaxed) == 0 {
            let fsr = offered_by(Generator::Fsr).err().unwrap_or_default();
            format!("DLSS: {why}; FSR: {fsr}")
        } else {
            format!("{}: {why}", generator.name())
        }
    })
}

/// Requests `count` generated frames per title frame (`0` disables).
pub fn ask(count: u32) -> u32 {
    ASKED.store(count.min(MOST_GENERATED), Relaxed);
    wanted().1
}

/// Requests generator (`1` DLSS, `2` FSR, `3` MVFG, `4` DittoSR, `None` auto).
pub fn ask_generator(which: Option<u32>) {
    ASKED_GENERATOR.store(
        match which {
            Some(n @ (1..=4)) => n,
            _ => 0,
        },
        Relaxed,
    );
}

/// For the settings menu: how frame generation stands against what was
/// asked for, and which generator generates; empty while none is asked for.
pub fn status() -> String {
    let asked = asked();
    if asked == 0 {
        return String::new();
    }
    if let Some(said) = crate::slfg::status() {
        return said;
    }
    let (generator, most) = match offered() {
        Ok(found) => found,
        Err(why) => return mivc_core::i18n::format("status.not_there", &[&why]),
    };
    // The layer's upscaler, whose dispatch gives the inputs: as the title
    // was last told, without fixing what it is told first.
    if !crate::dlss::on() {
        return mivc_core::i18n::text("status.fg_needs_upscaler").to_owned();
    }
    let count = asked.min(most);
    let mut said = if (running(), generated_each()) != (Some(generator), count) {
        mivc_core::i18n::format("status.fg_next_present", &[&generator.name()])
    } else {
        match generator {
            Generator::Dlss => mivc_core::i18n::format("status.fg_dlss_active", &[&count, &(count + 1)]),
            Generator::Fsr => mivc_core::i18n::format("status.fg_fsr_active", &[&count, &(count + 1), &fsr_version()]),
            Generator::Mvfg => mivc_core::i18n::format("status.fg_mvfg_active", &[&count, &(count + 1)]),
            Generator::Ditto => mivc_core::i18n::format("status.fg_ditto_active", &[&count, &(count + 1)]),
        }
    };
    if asked > most {
        said.push(' ');
        said.push_str(&mivc_core::i18n::format("status.fg_most", &[&(most + 1)]));
    }
    if let Some((shown, hz)) = refresh_capped() {
        said.push(' ');
        let shown = format!("{shown:.1}");
        said.push_str(&mivc_core::i18n::format("status.fg_refresh_cap", &[&(count + 1), &shown, &hz]));
    }
    if generator == Generator::Dlss
        && let Some(note) = crate::mfg::status_note()
    {
        said.push(' ');
        said.push_str(&note);
    }
    said
}

/// Active FSR FG version string (current context or newest offered).
fn fsr_version() -> String {
    held(&FSR_RUNS).clone().unwrap_or_else(|| {
        FSR_VERSIONS.get().and_then(|v| v.first()).map_or_else(|| "?".to_owned(), |v| format!("{v} (offered)"))
    })
}

/// What was asked for.
fn asked() -> u32 {
    ASKED.load(Relaxed)
}

/// The generator asked for, and the count asked for within what it offers.
fn wanted() -> (Generator, u32) {
    let generator = chosen();
    match offered_by(generator) {
        Ok(most) if can(generator) => (generator, asked().min(most)),
        _ => (generator, 0),
    }
}

/// Active generated frame count and generator id (changed only by `switch` under `PRESENTING`).
static GENERATED_EACH: AtomicU32 = AtomicU32::new(0);
static RUNNING: AtomicU32 = AtomicU32::new(0);

/// The frames generated to each of the title's now (0: off).
pub fn generated_each() -> u32 {
    GENERATED_EACH.load(Relaxed)
}

/// Active backend tag (`SL`, `SL sm86`, `NGX`, etc.) for the corner HUD.
pub(crate) fn backend_tag() -> &'static str {
    let sl = crate::slfg::live();
    let sm86 = crate::mfg::sm86_loaded();
    let ext = crate::mfg::external_loaded();
    match running() {
        Some(Generator::Dlss) if sl && sm86 => "SL·sm86",
        Some(Generator::Dlss) if sl && ext => "SL·ext",
        Some(Generator::Dlss) if sl => "SL",
        Some(Generator::Dlss) if sm86 => "NGX·sm86",
        Some(Generator::Dlss) if ext => "NGX·ext",
        Some(Generator::Dlss) => "NGX",
        Some(Generator::Fsr) => "FSR",
        Some(Generator::Mvfg) => "MVFG",
        Some(Generator::Ditto) => "Ditto",
        None => "",
    }
}

/// The generator that generates now.
pub fn running() -> Option<Generator> {
    Generator::ALL.into_iter().find(|g| g.index() as u32 + 1 == RUNNING.load(Relaxed))
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Title camera snapshot (row-major axes/position plus projection parameters).
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub matrix: [[f32; 4]; 4],
    pub near: f32,
    pub far: f32,
    pub fov_degrees: f32,
    pub aspect: f32,
}

static CAMERA_SOURCE: OnceLock<fn() -> Option<Camera>> = OnceLock::new();

/// Registers the camera getter invoked during upscaler dispatch recording.
pub fn set_camera_source(source: fn() -> Option<Camera>) {
    let _ = CAMERA_SOURCE.set(source);
}

/// Probes available FG backends once and returns startup summary lines.
pub fn prepare() -> Vec<String> {
    let mut lines = Vec::new();
    for generator in Generator::ALL {
        let _ = OFFERED[generator.index()].get_or_init(|| match generator {
            Generator::Dlss => available_dlss(),
            Generator::Fsr => available_fsr(),
            Generator::Mvfg => available_mvfg(),
            Generator::Ditto => available_ditto(),
        });
        let found = offered_by(generator);
        let name = generator.name();
        lines.push(match found {
            Ok(most) => format!(
                "frame generation by {name} available: at most {most} generated to each frame of the title ({}x){}",
                most + 1,
                match generator {
                    Generator::Dlss | Generator::Mvfg | Generator::Ditto => String::new(),
                    Generator::Fsr => format!("; versions {}", FSR_VERSIONS.get().map_or(String::new(), |v| v.join(", "))),
                }
            ),
            Err(why) => format!("frame generation by {name} not there: {why}"),
        });
    }
    let ((generator, start), asked) = (wanted(), asked());
    let name = generator.name();
    lines.push(format!(
        "frame generation {}; changed in the layer's menu, made at the first present it is on for",
        match start {
            0 => "off at the start".to_owned(),
            n if n < asked => format!("by {name} at the start, {n} generated to each frame ({}x; asked {}x)", n + 1, asked + 1),
            n => format!("by {name} at the start, {n} generated to each frame ({}x)", n + 1),
        },
    ));
    lines
}

/// The most frames NGX's feature generates to one of the title's, or why
/// it is not there.
fn available_dlss() -> Result<u32, String> {
    let ngx = crate::dlss::ngx().ok_or("NGX is not ready (DLSS's line says why)")?;
    if CAMERA_SOURCE.get().is_none() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    let _held = crate::dlss::lock();
    let mut caps = std::ptr::null_mut();
    // SAFETY: the core's export; it writes the map's pointer.
    let result = unsafe { (ngx.capability)(&mut caps) };
    if !succeeded(result) || caps.is_null() {
        return Err(format!(
            "NGX gave no capability parameters ({})",
            result_text(result)
        ));
    }
    let map = Map { params: caps, layout: ngx.layout };
    let available = map.get_i32(c"FrameGeneration.Available");
    let old_driver = map.get_i32(c"FrameGeneration.NeedsUpdatedDriver");
    let init_result = map.get_i32(c"FrameGeneration.FeatureInitResult");
    let driver = (map.get_u32(c"FrameGeneration.MinDriverVersionMajor"), map.get_u32(c"FrameGeneration.MinDriverVersionMinor"));
    let most = map.get_u32(c"DLSSG.MultiFrameCountMax");
    // SAFETY: a map from the capability call, which the caller destroys.
    unsafe { (ngx.destroy)(caps) };
    if old_driver.is_some_and(|v| v != 0) {
        return Err(format!("frame generation needs a newer driver (at least {:?}.{:?})", driver.0, driver.1));
    }
    if available != Some(1) {
        return Err(format!(
            "frame generation is not available (FrameGeneration.Available {available:?}, FeatureInitResult \
             {}; the model nvngx_dlssg.dll is looked for in {})",
            init_result_text(init_result),
            models_place(crate::dlss::model_folder().is_some())
        ));
    }
    if let Some(note) = count_note(most, crate::dlss::model_folder().is_some(), dlssg_version) {
        tracing::info!("{note}");
    }
    crate::mfg::try_unlock_loaded_providers();
    Ok(most.unwrap_or(1).clamp(1, MOST_GENERATED))
}

/// Where NGX looks for the model `nvngx_dlssg.dll`.
fn models_place(folder_named: bool) -> &'static str {
    if folder_named {
        "the model folder MIVC_DLSS_PATH"
    } else {
        "MiamiViceRuntime.exe's folder, as MIVC_DLSS_PATH names no model folder"
    }
}

/// Note printed when NGX reports no max multi-frame count.
fn count_note(
    most: Option<u32>,
    folder_named: bool,
    dlssg_version: impl FnOnce() -> String,
) -> Option<String> {
    most.is_none().then(|| {
        format!(
            "frame generation by DLSS: NGX reports no maximum number of generated frames \
             (DLSSG.MultiFrameCountMax), so at most 1 is generated to each frame of the title (2x)\n  3x and 4x may \
             need a newer nvngx_dlssg.dll in {}; {}",
            models_place(folder_named),
            dlssg_version()
        )
    })
}

/// File version read from a Windows DLL VS_FIXEDFILEINFO resource.
fn file_version(file: &[u8]) -> Option<[u16; 4]> {
    let start = [0xFEEF_04BD_u32.to_le_bytes(), 0x0001_0000_u32.to_le_bytes()].concat();
    let at = file.windows(start.len()).position(|w| w == start)?;
    let u32_at = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
    let (most, least) = (u32_at(at + 8)?, u32_at(at + 12)?);
    Some([
        (most >> 16) as u16,
        most as u16,
        (least >> 16) as u16,
        least as u16,
    ])
}

/// Formats loaded vs model-folder version information for `nvngx_dlssg.dll`.
fn dlssg_version_said(loaded: Option<[u16; 4]>, in_folder: Option<[u16; 4]>) -> String {
    let dotted = |v: [u16; 4]| format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3]);
    match (loaded, in_folder) {
        (Some(version), _) => format!("the nvngx_dlssg.dll loaded is version {}", dotted(version)),
        (None, Some(version)) => format!(
            "the nvngx_dlssg.dll in the model folder is version {}; NGX may have loaded another",
            dotted(version)
        ),
        (None, None) => {
            "no nvngx_dlssg.dll is loaded by that name or in the model folder: its version is not known".to_owned()
        }
    }
}

/// Reads the loaded or model-folder `nvngx_dlssg.dll` version string.
fn dlssg_version() -> String {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    const FILE: &str = "nvngx_dlssg.dll";
    let loaded = || {
        let name: Vec<u16> = FILE.encode_utf16().chain(Some(0)).collect();
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if module.is_null() {
            return None;
        }
        let mut path = [0u16; 1024];
        let length =
            unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
        let path = path
            .get(..length)
            .filter(|p| !p.is_empty() && p.len() < 1024)?;
        file_version(&std::fs::read(std::ffi::OsString::from_wide(path)).ok()?)
    };
    let in_folder = || {
        let folder = crate::dlss::model_folder()?;
        file_version(&std::fs::read(std::path::Path::new(&folder).join(FILE)).ok()?)
    };
    let loaded = loaded();
    let in_folder = if loaded.is_none() { in_folder() } else { None };
    dlssg_version_said(loaded, in_folder)
}

#[cfg(test)]
mod dlssg_version_tests {
    use super::{count_note, dlssg_version, dlssg_version_said, file_version, models_place};

    fn fixed(structure: u32, version: [u16; 4]) -> Vec<u8> {
        let [major, minor, build, revision] = version.map(u32::from);
        [
            0xFEEF_04BD,
            structure,
            (major << 16) | minor,
            (build << 16) | revision,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect()
    }

    #[test]
    fn a_file_version_is_read_from_the_version_resource() {
        let mut file = vec![0x4D, 0x5A, 0x90, 0x00, 0x03];
        file.extend(fixed(0x0001_0000, [310, 2, 1, 0]));
        file.extend([0u8; 16]);
        assert_eq!(file_version(&file), Some([310, 2, 1, 0]));
    }

    #[test]
    fn the_signature_in_code_before_the_resource_is_passed_over() {
        let mut file = fixed(0x00D8_850F, [442, 0, 18432, 0]);
        file.extend([0xCC; 3]);
        file.extend(fixed(0x0001_0000, [310, 9, 16, 0]));
        assert_eq!(file_version(&file), Some([310, 9, 16, 0]));
    }

    #[test]
    fn a_file_without_a_version_resource_has_no_version() {
        assert_eq!(file_version(b"MZ, and nothing of a version"), None);
        assert_eq!(file_version(&fixed(0x00D8_850F, [442, 0, 18432, 0])), None);
        assert_eq!(
            file_version(&fixed(0x0001_0000, [310, 2, 1, 0])[..12]),
            None
        );
        assert_eq!(file_version(&[]), None);
    }

    #[test]
    fn the_loaded_file_is_the_one_whose_version_is_said_to_be_in_use() {
        let said = dlssg_version_said(Some([310, 2, 1, 0]), Some([310, 9, 16, 0]));
        assert_eq!(said, "the nvngx_dlssg.dll loaded is version 310.2.1.0");
    }

    #[test]
    fn the_folders_file_is_not_said_to_be_the_one_in_use() {
        let said = dlssg_version_said(None, Some([310, 9, 16, 0]));
        assert_eq!(
            said,
            "the nvngx_dlssg.dll in the model folder is version 310.9.16.0; NGX may have loaded another"
        );
    }

    #[test]
    fn no_file_found_is_said_so() {
        let said = dlssg_version_said(None, None);
        assert_eq!(
            said,
            "no nvngx_dlssg.dll is loaded by that name or in the model folder: its version is not known"
        );
    }

    #[test]
    fn something_is_said_of_this_process() {
        let said = dlssg_version();
        assert!(said.contains("nvngx_dlssg.dll"), "{said}");
    }

    #[test]
    fn a_missing_most_count_is_noted_with_the_models_version() {
        let note = count_note(None, true, || {
            "the nvngx_dlssg.dll loaded is version 310.2.1.0".to_owned()
        })
        .expect("a note");
        assert!(
            note.contains("at most 1 is generated to each frame of the title (2x)"),
            "{note}"
        );
        assert!(note.starts_with("frame generation by DLSS: "), "{note}");
        assert!(note.contains("DLSSG.MultiFrameCountMax"), "{note}");
        assert!(
            note.contains("3x and 4x may need a newer nvngx_dlssg.dll"),
            "{note}"
        );
        assert!(
            note.ends_with(
                "in the model folder MIVC_DLSS_PATH; the nvngx_dlssg.dll loaded is version 310.2.1.0"
            ),
            "{note}"
        );
    }

    #[test]
    fn without_a_model_folder_the_note_names_the_programs_own() {
        let note =
            count_note(None, false, || "its version is not known".to_owned()).expect("a note");
        assert!(
            note.ends_with(
                "nvngx_dlssg.dll in MiamiViceRuntime.exe's folder, as MIVC_DLSS_PATH names no model folder; its version is not known"
            ),
            "{note}"
        );
        assert!(!note.contains("the model folder MIVC_DLSS_PATH"), "{note}");
    }

    #[test]
    fn the_models_place_is_the_folder_named_or_the_programs_own() {
        assert_eq!(models_place(true), "the model folder MIVC_DLSS_PATH");
        assert_eq!(
            models_place(false),
            "MiamiViceRuntime.exe's folder, as MIVC_DLSS_PATH names no model folder"
        );
    }

    #[test]
    fn a_most_count_ngx_reports_is_not_noted_and_no_file_is_read() {
        for most in [1, 3] {
            assert_eq!(
                count_note(Some(most), true, || panic!("the version was asked for")),
                None
            );
            assert_eq!(
                count_note(Some(most), false, || panic!("the version was asked for")),
                None
            );
        }
    }
}

/// Returns max generated frames MVFG supports, or why camera source is missing.
fn available_mvfg() -> Result<u32, String> {
    if CAMERA_SOURCE.get().is_none() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    Ok(crate::mvfg::MOST)
}

fn available_fsr() -> Result<u32, String> {
    let amd = crate::ffx::Library::Amd;
    crate::ffx::prepare(amd).map_err(|why| format!("AMD's FidelityFX runtime is not there: {why}"))?;
    if CAMERA_SOURCE.get().is_none() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    let versions: Vec<String> =
        crate::ffx::versions(amd, crate::ffx::CREATE_FRAMEGENERATION).into_iter().map(|(_, name)| name).collect();
    if versions.is_empty() {
        return Err("AMD's FidelityFX runtime offers no frame generation on this card".to_owned());
    }
    let _ = FSR_VERSIONS.set(versions);
    Ok(FSR_MOST)
}

/// Returns max generated frames DittoSR supports, or why runtime is missing.
fn available_ditto() -> Result<u32, String> {
    crate::ffx::prepare(crate::ffx::Library::Ditto).map_err(|why| format!("DittoSR is not there: {why}"))?;
    if CAMERA_SOURCE.get().is_none() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    Ok(FSR_MOST)
}

/// What the layer's answer to the title's upscaler dispatch (DLSS's or
/// FSR's) knows of the frame.
pub(crate) struct Dispatched {
    /// The title's depth and motion vector textures.
    pub depth: This,
    pub vectors: This,
    pub render: [u32; 2],
    pub upscale: [u32; 2],
    pub vectors_scale: [f32; 2],
    /// As passed to the upscaler, in render pixels.
    pub jitter: [f32; 2],
    pub reset: bool,
    /// The two plane distances of the description (the title swaps them
    /// when its depth is inverted) and its vertical field of view, radians.
    pub planes: [f32; 2],
    pub fov: f32,
    pub depth_inverted: bool,
    pub vectors_jittered: bool,
    pub vectors_at_output: bool,
}

/// Our copies of a frame's depth and motion vectors. Whoever names them in
/// a list holds a share until the list has run.
struct InputCopies {
    depth: ID3D12Resource,
    vectors: ID3D12Resource,
    /// Width, height and format of the title's two textures.
    made_for: [(u64, u32, i32); 2],
}

/// A frame's inputs, from its dispatch to its present.
struct Inputs {
    copies: Arc<InputCopies>,
    render: [u32; 2],
    /// The part of the motion vector texture the frame uses.
    vectors_size: [u32; 2],
    vectors_scale: [f32; 2],
    jitter: [f32; 2],
    reset: bool,
    planes: [f32; 2],
    fov: f32,
    depth_inverted: bool,
    vectors_jittered: bool,
    vectors_at_output: bool,
    camera: Option<Camera>,
    consumed: crate::framewarp::ConsumedInput,
    serial: u64,
    nr_epoch: u64,
}

static COPIES: Mutex<Option<Arc<InputCopies>>> = Mutex::new(None);

/// Inputs by the title list their dispatch was recorded into, until that
/// list is submitted (or None on an explicit upscale miss); and whether there are any.
static PENDING: Mutex<Vec<(usize, Option<Inputs>)>> = Mutex::new(Vec::new());
static PENDING_ANY: AtomicBool = AtomicBool::new(false);

/// The inputs of the dispatch last submitted, until a present takes them.
static SUBMITTED: Mutex<Option<Option<Inputs>>> = Mutex::new(None);

fn take_submitted() -> Option<Inputs> {
    let submitted = held(&SUBMITTED).take();
    if matches!(submitted, Some(None)) && crate::framewarp::active() {
        crate::framewarp::missed_present();
    }
    submitted.flatten()
}

// Since the last report.
/// By generator ([`Generator::index`]).
static GENERATED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static PRESENTED: AtomicU64 = AtomicU64::new(0);
static TITLE_FRAMES: AtomicU64 = AtomicU64::new(0);
/// By generator.
static FAILED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static NO_INPUTS: AtomicU64 = AtomicU64::new(0);
static NO_CAMERA: AtomicU64 = AtomicU64::new(0);
static STEPPED_ASIDE: AtomicU64 = AtomicU64::new(0);
static RESETS: AtomicU64 = AtomicU64::new(0);
static LATE: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
/// The display refresh (Hz, 0: not known) that shown pictures are held to.
static REFRESH_HZ: AtomicU32 = AtomicU32::new(0);
/// Pictures shown per title frame, smoothed, in tenths (0: none yet).
static SHOWN_TENTHS: AtomicU32 = AtomicU32::new(0);

/// While the display's refresh holds frame generation back: pictures shown per title frame, and the refresh.
pub fn refresh_capped() -> Option<(f32, u32)> {
    let (hz, tenths, each) = (REFRESH_HZ.load(Relaxed), SHOWN_TENTHS.load(Relaxed), generated_each());
    (hz != 0 && each != 0 && tenths != 0 && tenths < (each + 1) * 10).then(|| (tenths as f32 / 10.0, hz))
}
static COPIED: AtomicU64 = AtomicU64::new(0);
static UNSUBMITTED: AtomicU64 = AtomicU64::new(0);
/// Since the start; by generator.
static FEATURES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static COPIES_MADE: AtomicU64 = AtomicU64::new(0);

fn describe(texture: &ID3D12Resource) -> (D3D12_RESOURCE_DESC, (u64, u32, i32)) {
    // SAFETY: a live resource.
    let desc = unsafe { texture.GetDesc() };
    (desc, (desc.Width, desc.Height, desc.Format.0))
}

/// A texture of ours like `desc`, in `state`.
pub(crate) fn texture(desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> Option<ID3D12Resource> {
    let host = crate::host::host()?;
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    match unsafe { host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made) } {
        Ok(()) => made.inspect(|t| {
            crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &heap, t);
            crate::residency::set_resource(&host.device, t, crate::residency::Priority::Critical);
        }),
        Err(e) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(
                    error = %e,
                    width = desc.Width,
                    height = desc.Height,
                    format = desc.Format.0,
                    "frame generation: a texture of ours could not be made (said once)"
                );
            }
            None
        }
    }
}

/// Our copies for a depth and a motion vector texture of the title: the
/// ones there are if they fit, else new ones.
fn input_copies(depth: &ID3D12Resource, vectors: &ID3D12Resource) -> Option<Arc<InputCopies>> {
    let (depth_desc, depth_key) = describe(depth);
    let (vectors_desc, vectors_key) = describe(vectors);
    let mut slot = held(&COPIES);
    if let Some(copies) = slot.as_ref().filter(|c| c.made_for == [depth_key, vectors_key]) {
        return Some(copies.clone());
    }
    // As the title's, less what only its own use needs: a copy is written
    // by copies and read by the feature.
    let like = |mut desc: D3D12_RESOURCE_DESC| {
        desc.Alignment = 0;
        desc.Flags &= D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        desc
    };
    let made = Arc::new(InputCopies {
        depth: texture(&like(depth_desc), INPUT_REST)?,
        vectors: texture(&like(vectors_desc), INPUT_REST)?,
        made_for: [depth_key, vectors_key],
    });
    COPIES_MADE.fetch_add(1, Relaxed);
    tracing::debug!(
        depth = format_args!("{}x{} format {}", depth_key.0, depth_key.1, depth_key.2),
        motion_vectors = format_args!("{}x{} format {}", vectors_key.0, vectors_key.1, vectors_key.2),
        "frame generation: copies of the frame's depth and motion vectors made"
    );
    *slot = Some(made.clone());
    Some(made)
}

fn wants_inputs() -> bool {
    generated_each() != 0
        || (crate::slfg::live() && asked() != 0)
        || crate::xefg::on()
        || crate::framewarp::wants_inputs()
        || crate::dlss::nr::epoch() != 0
}

/// Records depth, motion vectors, and camera from the title's upscaler dispatch.
pub(crate) fn dispatched(list: &HostList, title_list: This, d: &Dispatched) {
    // Streamline's frame generation (`crate::slfg`), Frame Warp, XeSS FG and NR share these copies.
    if !wants_inputs() {
        return;
    }
    let _zone = mivc_tracy::zone!("frame generation: copy the frame's inputs");
    let (Some(depth), Some(vectors)) = (crate::resource::host_resource(d.depth), crate::resource::host_resource(d.vectors)) else {
        missed_upscale(Some(title_list));
        return;
    };
    let Some(copies) = input_copies(depth, vectors) else {
        missed_upscale(Some(title_list));
        return;
    };
    const COPY_SOURCE: u32 = 0x800;
    crate::list::uses(list, d.depth, COPY_SOURCE);
    crate::list::uses(list, d.vectors, COPY_SOURCE);
    // SAFETY: open host list, title textures in upscaler-read layout, and rest-state copies.
    unsafe {
        list.list.ResourceBarrier(&[
            transition(&copies.depth, INPUT_REST, D3D12_RESOURCE_STATE_COPY_DEST),
            transition(&copies.vectors, INPUT_REST, D3D12_RESOURCE_STATE_COPY_DEST),
        ]);
        list.list.CopyResource(&copies.depth, depth);
        list.list.CopyResource(&copies.vectors, vectors);
        list.list.ResourceBarrier(&[
            transition(&copies.depth, D3D12_RESOURCE_STATE_COPY_DEST, INPUT_REST),
            transition(&copies.vectors, D3D12_RESOURCE_STATE_COPY_DEST, INPUT_REST),
        ]);
    }
    list.hold(Box::new(copies.clone()));
    COPIED.fetch_add(1, Relaxed);
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let nr_epoch = crate::dlss::nr::epoch();
    let serial = if nr_epoch == 0 { 0 } else { SERIAL.fetch_add(1, Relaxed) + 1 };
    let inputs = Inputs {
        copies,
        render: d.render,
        vectors_size: if d.vectors_at_output { d.upscale } else { d.render },
        vectors_scale: d.vectors_scale,
        jitter: d.jitter,
        reset: d.reset,
        planes: d.planes,
        fov: d.fov,
        depth_inverted: d.depth_inverted,
        vectors_jittered: d.vectors_jittered,
        vectors_at_output: d.vectors_at_output,
        camera: CAMERA_SOURCE.get().and_then(|read| read()),
        consumed: crate::framewarp::snapshot_consumed(),
        serial,
        nr_epoch,
    };
    let warp = crate::framewarp::active().then(|| {
        let view = inputs.camera.as_ref().filter(|_| !inputs.reset).and_then(|c| View::of(c, &inputs));
        (view, inputs.consumed)
    });
    let cut = pending_input(title_list, Some(inputs));
    if let Some((view, consumed)) = warp {
        crate::framewarp::publish_view(view.filter(|_| !cut), consumed);
    }
}

/// Replaces pending inputs on `title_list` with an explicit miss marker.
pub(crate) fn missed_upscale(title_list: Option<This>) {
    if let Some(title_list) = title_list && wants_inputs() {
        pending_input(title_list, None);
    }
    if crate::framewarp::active() {
        crate::framewarp::publish_view(None, crate::framewarp::snapshot_consumed());
    }
}

fn pending_input(title_list: This, later: Option<Inputs>) -> bool {
    let key = title_list as usize;
    if key == 0 {
        return true;
    }
    let mut pending = held(&PENDING);
    let mut cut = false;
    let dropped = replace_pending(&mut pending, key, later, |later, earlier| {
        if let (Some(later), Some(earlier)) = (later, earlier) {
            later.reset |= earlier.reset;
        } else {
            cut = true;
        }
    });
    if dropped {
        UNSUBMITTED.fetch_add(1, Relaxed);
        cut = true;
    }
    PENDING_ANY.store(true, Relaxed);
    cut
}

fn take_pending<T>(pending: &mut Vec<(usize, T)>, list: usize) -> Option<T> {
    let index = pending.iter().position(|(key, _)| *key == list)?;
    Some(pending.remove(index).1)
}

// --- Pending inputs ---

/// `later` as `list`'s inputs in place of any it had, `carry` taking over what of the earlier still
/// counts; true where the oldest of eight lists never submitted was dropped for it.
fn replace_pending<T>(pending: &mut Vec<(usize, T)>, list: usize, mut later: T, carry: impl FnOnce(&mut T, T)) -> bool {
    if let Some(earlier) = take_pending(pending, list) {
        carry(&mut later, earlier);
    }
    let dropped = pending.len() >= 8;
    if dropped {
        pending.remove(0);
    }
    pending.push((list, later));
    dropped
}

/// The title discards this recording on list reset or destruction. Inputs
/// already moved to SUBMITTED still belong to the upcoming present.
pub(crate) fn discard_recording(list: This) {
    if !PENDING_ANY.load(Relaxed) {
        return;
    }
    let mut pending = held(&PENDING);
    let _ = take_pending(&mut pending, list as usize);
    PENDING_ANY.store(!pending.is_empty(), Relaxed);
}

/// Moves inputs for submitted `lists` from `PENDING` into `SUBMITTED`.
pub(crate) fn submitted(lists: &[This]) {
    if !PENDING_ANY.load(Relaxed) {
        return;
    }
    let mut pending = held(&PENDING);
    for &list in lists {
        if let Some(mut entry) = take_pending(&mut pending, list as usize) {
            let mut submitted = held(&SUBMITTED);
            // A dispatch no present took: its reset still counts.
            if let (Some(inputs), Some(Some(earlier))) = (&mut entry, submitted.as_ref()) {
                inputs.reset |= earlier.reset;
            }
            *submitted = Some(entry);
        }
    }
    PENDING_ANY.store(!pending.is_empty(), Relaxed);
}

#[cfg(test)]
#[test]
fn a_discarded_recording_has_no_inputs_when_its_list_is_reused() {
    let mut pending = vec![(1, "discarded recording"), (2, "another list")];
    assert_eq!(take_pending(&mut pending, 1), Some("discarded recording"));
    assert_eq!(take_pending(&mut pending, 1), None);
    assert_eq!(take_pending(&mut pending, 2), Some("another list"));
}

#[cfg(test)]
#[test]
fn a_second_dispatch_on_a_list_keeps_the_first_ones_reset() {
    let carry = |later: &mut (bool, u32), earlier: (bool, u32)| later.0 |= earlier.0;
    let mut pending = vec![(2, (false, 20))];
    // The change of size's dispatch (reset), then another on the same list before it is submitted.
    assert!(!replace_pending(&mut pending, 1, (true, 10), carry));
    assert!(!replace_pending(&mut pending, 1, (false, 11), carry));
    assert_eq!(take_pending(&mut pending, 1), Some((true, 11)));
    assert_eq!(take_pending(&mut pending, 2), Some((false, 20)));
    // Eight lists never submitted: the oldest goes.
    let mut full: Vec<(usize, (bool, u32))> = (0..8).map(|k| (k, (false, 0))).collect();
    assert!(replace_pending(&mut full, 9, (false, 9), carry));
    assert_eq!(full.len(), 8);
    assert_eq!(take_pending(&mut full, 0), None);
}

/// Per-frame depth, motion vector, and epoch inputs passed to DLSS 5 Neural Rendering.
pub(crate) struct NrInputs {
    pub(crate) depth: ID3D12Resource,
    pub(crate) vectors: ID3D12Resource,
    pub(crate) render: [u32; 2],
    pub(crate) vectors_size: [u32; 2],
    pub(crate) vectors_scale: [f32; 2],
    pub(crate) reset: bool,
    pub(crate) depth_inverted: bool,
    pub(crate) serial: u64,
    pub(crate) hold: Box<dyn std::any::Any + Send>,
}

/// Peeks or consumes submitted inputs for Neural Rendering before FG/Frame Warp.
pub(crate) fn peek_for_nr(epoch: u64) -> Option<NrInputs> {
    let taken_later = crate::xefg::presents()
        || (crate::slfg::live() && asked() != 0)
        || generated_each() != 0
        || crate::framewarp::active();
    let submitted = &mut *held(&SUBMITTED);
    let result = submitted.as_ref().and_then(Option::as_ref).and_then(|i| {
        if i.nr_epoch != epoch {
            return None;
        }
        Some(NrInputs {
            depth: i.copies.depth.clone(),
            vectors: i.copies.vectors.clone(),
            render: i.render,
            vectors_size: i.vectors_size,
            vectors_scale: i.vectors_scale,
            reset: i.reset,
            depth_inverted: i.depth_inverted,
            serial: i.serial,
            hold: Box::new(i.copies.clone()),
        })
    });
    if !taken_later {
        *submitted = None;
    }
    result
}

pub(crate) fn release_nr_inputs() {
    if !wants_inputs() && asked() == 0 {
        forget_inputs();
        *held(&COPIES) = None;
    }
}

/// Takes submitted upscaler depth + camera inputs for Reflex 2 Frame Warp.
pub(crate) fn take_for_framewarp() -> Option<crate::framewarp::WarpFrameInputs> {
    let i = take_submitted()?;
    let view = i.camera.as_ref().and_then(|c| View::of(c, &i))?;
    Some(crate::framewarp::WarpFrameInputs {
        depth: i.copies.depth.clone(),
        depth_size: i.render,
        depth_inverted: i.depth_inverted,
        reset: i.reset,
        view,
        consumed: i.consumed,
    })
}

/// Per-frame depth, motion vector, and camera inputs passed to Intel XeSS FG.
pub(crate) struct XefgInputs {
    pub(crate) depth: ID3D12Resource,
    pub(crate) vectors: ID3D12Resource,
    pub(crate) vectors_size: [u32; 2],
    pub(crate) vectors_scale: [f32; 2],
    pub(crate) jitter: [f32; 2],
    pub(crate) reset: bool,
    pub(crate) depth_inverted: bool,
    pub(crate) vectors_jittered: bool,
    pub(crate) vectors_at_output: bool,
    pub(crate) camera: Option<([[f32; 4]; 4], [[f32; 4]; 4])>,
}

/// The inputs of the last frame submitted, taken. Our copies rest in [`INPUT_REST`] between lists.
pub(crate) fn take_for_xefg() -> Option<XefgInputs> {
    let i = take_submitted()?;
    let camera = i.camera.as_ref().and_then(|c| View::of(c, &i)).map(|v| (single(&v.from_world), single(&v.to_clip)));
    Some(XefgInputs {
        depth: i.copies.depth.clone(),
        vectors: i.copies.vectors.clone(),
        vectors_size: i.vectors_size,
        vectors_scale: i.vectors_scale,
        jitter: i.jitter,
        reset: i.reset,
        depth_inverted: i.depth_inverted,
        vectors_jittered: i.vectors_jittered,
        vectors_at_output: i.vectors_at_output,
        camera,
    })
}

/// The state our input copies rest in between lists.
pub(crate) const XEFG_INPUT_STATE: D3D12_RESOURCE_STATES = INPUT_REST;

type M4 = [[f64; 4]; 4];

fn mul(a: &M4, b: &M4) -> M4 {
    let mut out = [[0.0; 4]; 4];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

fn single(m: &M4) -> [[f32; 4]; 4] {
    m.map(|row| row.map(|v| v as f32))
}

/// A camera as the feature wants it. Vectors are rows and a matrix stands
/// to their right, as in the title: translation in the fourth row.
#[derive(Clone, Copy)]
pub(crate) struct View {
    /// Camera space to the world, and back.
    pub(crate) to_world: M4,
    pub(crate) from_world: M4,
    /// Camera space to clip space without jitter, and back.
    pub(crate) to_clip: M4,
    pub(crate) from_clip: M4,
    pub(crate) near: f32,
    pub(crate) far: f32,
    /// Radians.
    pub(crate) fov: f32,
    pub(crate) aspect: f32,
}

impl View {
    /// Builds camera view from viewport record if orthogonal and matching dispatch projection.
    fn of(camera: &Camera, inputs: &Inputs) -> Option<View> {
        let m = camera.matrix;
        let axis = |i: usize| [f64::from(m[i][0]), f64::from(m[i][1]), f64::from(m[i][2])];
        let (right, up, back, at) = (axis(0), axis(1), axis(2), axis(3));
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let all = [right, up, back, at];
        if !all.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        let unit = |a: [f64; 3]| (dot(a, a) - 1.0).abs() < 0.02;
        let square = |a: [f64; 3], b: [f64; 3]| dot(a, b).abs() < 0.02;
        if !(unit(right) && unit(up) && unit(back) && square(right, up) && square(up, back) && square(back, right)) {
            return None;
        }
        // Whichever way round the record has them (the title swaps the
        // dispatch's two when its depth is inverted).
        let (near, far) = (f64::from(camera.near.min(camera.far)), f64::from(camera.near.max(camera.far)));
        let fov = f64::from(camera.fov_degrees).to_radians();
        let aspect = f64::from(camera.aspect);
        if !(near > 0.0 && far > near && far.is_finite() && fov > 0.01 && fov < 3.1 && aspect > 0.1 && aspect < 10.0) {
            return None;
        }
        // The dispatch's planes and field of view come from this record.
        let (least, most) = (f64::from(inputs.planes[0].min(inputs.planes[1])), f64::from(inputs.planes[0].max(inputs.planes[1])));
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-3 * a.abs().max(b.abs());
        if !(close(near, least) && close(far, most) && close(fov, f64::from(inputs.fov))) {
            return None;
        }
        let to_world = [
            [right[0], right[1], right[2], 0.0],
            [up[0], up[1], up[2], 0.0],
            [back[0], back[1], back[2], 0.0],
            [at[0], at[1], at[2], 1.0],
        ];
        // The inverse of a rotation and a translation.
        let from_world = [
            [right[0], up[0], back[0], 0.0],
            [right[1], up[1], back[1], 0.0],
            [right[2], up[2], back[2], 0.0],
            [-dot(at, right), -dot(at, up), -dot(at, back), 1.0],
        ];
        // The camera looks down its negative third axis; depth runs from 0
        // at the near plane to 1 at the far one, or the other way round.
        let (sx, sy) = (1.0 / ((fov / 2.0).tan() * aspect), 1.0 / (fov / 2.0).tan());
        let (a, b) = if inputs.depth_inverted {
            (near / (far - near), near * far / (far - near))
        } else {
            (far / (near - far), near * far / (near - far))
        };
        let to_clip = [[sx, 0.0, 0.0, 0.0], [0.0, sy, 0.0, 0.0], [0.0, 0.0, a, -1.0], [0.0, 0.0, b, 0.0]];
        let from_clip = [[1.0 / sx, 0.0, 0.0, 0.0], [0.0, 1.0 / sy, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0 / b], [0.0, 0.0, -1.0, a / b]];
        Some(View { to_world, from_world, to_clip, from_clip, near: near as f32, far: far as f32, fov: fov as f32, aspect: aspect as f32 })
    }

    /// This camera's clip space to `other`'s.
    pub(crate) fn clip_to_clip_of(&self, other: &View) -> M4 {
        mul(&mul(&mul(&self.from_clip, &self.to_world), &other.from_world), &other.to_clip)
    }

    /// The camera in the world: its right, up and forward axes and its
    /// position.
    pub(crate) fn axes(&self) -> [[f32; 3]; 4] {
        let row = |i: usize, sign: f64| [0, 1, 2].map(|j| (self.to_world[i][j] * sign) as f32);
        [row(0, 1.0), row(1, 1.0), row(2, -1.0), row(3, 1.0)]
    }
}

/// A list of ours and its allocator, and our fence's value behind its
/// last run.
struct OwnList {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    sent: u64,
}

/// Kept frame, generated frames, and copied overlay planes for one title frame.
struct Pictures {
    kept: ID3D12Resource,
    generated: Vec<ID3D12Resource>,
    over: Vec<(ID3D12Resource, DXGI_FORMAT)>,
    made_for: (u32, u32, i32),
    /// Width, height and format of each of the title's planes over it.
    over_for: Vec<(u64, u32, i32)>,
}

/// What a generator's feature is made for: one is made again when any of
/// it changes.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Made {
    generator: Generator,
    /// The pictures' width, height and format.
    picture: (u32, u32, i32),
    render: [u32; 2],
    /// FSR's creation flags ([`crate::fsrfg::flags`]); 0 for DLSS.
    flags: u32,
}

/// A generator's feature: NGX's, or AMD's context.
struct Feature {
    of: Of,
    made_for: Made,
}

enum Of {
    Ngx(NgxFeature),
    Fsr(crate::fsrfg::Context),
    Mvfg(crate::mvfg::Context),
}

/// NGX's feature and the map it is evaluated with.
struct NgxFeature {
    handle: usize,
    params: usize,
}

impl Drop for NgxFeature {
    fn drop(&mut self) {
        let Some(ngx) = crate::dlss::ngx() else { return };
        let _held = crate::dlss::lock();
        // SAFETY: valid NGX handles dropped only after all evaluating command lists finish.
        unsafe {
            let result = (ngx.release)(self.handle as *mut c_void);
            if !succeeded(result) {
                tracing::warn!(result = %result_text(result), "DLSS frame generation: the feature could not be released");
            }
            (ngx.destroy)(self.params as *mut Params);
        }
    }
}

/// One of our pictures to show.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Generated(usize),
    Kept,
}

/// A late pacer cannot display pictures at deadlines already passed.
/// Keep the newest one due, but never skip the title's own picture.
fn take_due(waiting: &mut VecDeque<(Instant, Shown)>, now: Instant) -> Option<(Shown, u64)> {
    let mut skipped = 0;
    while let Some(&(at, shown)) = waiting.front() {
        if at > now { break; }
        waiting.pop_front();
        if shown == Shown::Kept || waiting.front().is_none_or(|&(next, _)| next > now) {
            return Some((shown, skipped));
        }
        skipped += 1;
    }
    None
}

#[cfg(test)]
#[test]
fn late_pacer_skips_only_superseded_generated_pictures() {
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    let batch = || VecDeque::from([(at(8), Shown::Generated(1)), (at(16), Shown::Generated(2)), (at(24), Shown::Kept)]);
    let mut q = batch();
    assert!(take_due(&mut q, at(7)).is_none());
    for (ms, want) in [(8, Shown::Generated(1)), (16, Shown::Generated(2)), (24, Shown::Kept)] {
        assert!(take_due(&mut q, at(ms)) == Some((want, 0)));
    }
    let mut q = batch();
    assert!(take_due(&mut q, at(17)) == Some((Shown::Generated(2), 1)));
    assert!(take_due(&mut q, at(24)) == Some((Shown::Kept, 0)));
    let mut q = batch();
    assert!(take_due(&mut q, at(40)) == Some((Shown::Kept, 2)));
    assert!(q.is_empty());
}

/// A warped picture under DLSS-G needs its distortion field, or depth and vectors disagree.
fn use_warped_picture(path: Option<crate::framewarp::WarpPath>, warped: bool, recorded: bool) -> bool {
    use crate::framewarp::WarpPath;
    warped && match path {
        Some(WarpPath::FrameGeneration) => true,
        Some(WarpPath::RotationField) => recorded,
        _ => false,
    }
}

#[cfg(test)]
#[test]
fn distortion_field_and_warped_picture_are_paired() {
    use crate::framewarp::WarpPath::{FrameGeneration, RotationField};
    for recorded in [false, true] {
        assert!(!use_warped_picture(None, true, recorded));
        assert!(!use_warped_picture(Some(RotationField), false, recorded));
        assert!(!use_warped_picture(Some(FrameGeneration), false, recorded));
        assert!(use_warped_picture(Some(FrameGeneration), true, recorded));
        assert_eq!(use_warped_picture(Some(RotationField), true, recorded), recorded);
    }
}

const MAX_QUEUED_FRAMES: usize = 3;
const MAX_STALLED_FRAMES: usize = 5;
const BACKPRESSURE_QUEUE_PRESENT_US: u64 = 22_000;
const BACKPRESSURE_STALL_US: u64 = 34_000;

/// One generated title frame waiting to be shown by `pacer` on `present_queue`.
struct PendingFrame {
    swap_chain: IDXGISwapChain3,
    pictures: Arc<Pictures>,
    window: ([u32; 2], DXGI_FORMAT),
    gen_value: u64,
    each: u32,
    started: bool,
    waiting: VecDeque<(Instant, Shown)>,
}

/// CPU/generation-side state under `PRESENTING` (never held across `Present()` or long waits).
struct Presenting {
    swap_chain: IDXGISwapChain3,
    window: ([u32; 2], DXGI_FORMAT),
    gen_fence: ID3D12Fence,
    gen_sent: u64,
    gen_lists: Vec<OwnList>,
    gen_retiring: Vec<(u64, Box<dyn std::any::Any + Send>)>,
    present_fence: ID3D12Fence,
    pictures_pool: Vec<Arc<Pictures>>,
    feature: Option<Arc<Feature>>,
    refused: Option<Made>,
    proxy_rect: Option<[i32; 4]>,
    frames: VecDeque<PendingFrame>,
    last: Option<Instant>,
    gpu_interval: Duration,
    last_gpu_ready: Option<Instant>,
    /// The display's refresh (Hz, 0: not known), the share of it not yet used, and pictures shown per frame.
    refresh_hz: u32,
    shown_credit: f64,
    shown_avg: f64,
    earlier: Option<View>,
    anew: bool,
    step: Duration,
    failures: u32,
    warp_field: Option<crate::framewarp::field::Field>,
    field_refused: bool,
}

/// Present-queue and swap-chain state under `SWAP_PRESENTER` (decoupled from `PRESENTING`).
struct SwapPresenter {
    swap_chain: IDXGISwapChain3,
    gen_fence: ID3D12Fence,
    present_fence: ID3D12Fence,
    present_sent: u64,
    present_lists: Vec<OwnList>,
}

// SAFETY: free-threaded COM interfaces and state owned behind module mutexes.
unsafe impl Send for Presenting {}
unsafe impl Send for SwapPresenter {}
// SAFETY: two integers that name NGX objects, used under `crate::dlss::lock`.
unsafe impl Send for NgxFeature {}
unsafe impl Sync for NgxFeature {}

static PRESENTING: Mutex<Option<Presenting>> = Mutex::new(None);
static SWAP_PRESENTER: Mutex<Option<SwapPresenter>> = Mutex::new(None);
static PRESENT_RETIRING: Mutex<Vec<(u64, Box<dyn std::any::Any + Send>)>> = Mutex::new(Vec::new());
static LAST_PRESENT_US: AtomicU64 = AtomicU64::new(0);
static WAITING: Condvar = Condvar::new();
static PACER_WAKE: OnceLock<usize> = OnceLock::new();

fn pacer_wake_handle() -> Option<HANDLE> {
    let raw = *PACER_WAKE.get_or_init(|| {
        // SAFETY: creating an auto-reset Win32 event for waking `pacer`.
        unsafe { CreateEventW(None, false, false, None) }.map_or(0, |h| h.0 as usize)
    });
    (raw != 0).then(|| HANDLE(raw as *mut c_void))
}

fn wake_pacer() {
    if let Some(ev) = pacer_wake_handle() {
        // SAFETY: `ev` is a process-lifetime Win32 event handle.
        unsafe {
            let _ = SetEvent(ev);
        }
    }
    WAITING.notify_all();
}

struct HighResTimer(HANDLE);

impl HighResTimer {
    fn new() -> Option<Self> {
        // SAFETY: creating a thread-local high-resolution waitable timer.
        let handle = unsafe {
            CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)
        }
        .ok()?;
        (!handle.is_invalid()).then_some(Self(handle))
    }

    fn wait_or_wake(&self, dur: Duration, wake: Option<HANDLE>) {
        let due_100ns = -((dur.as_nanos() / 100).clamp(1, i64::MAX as u128) as i64);
        // SAFETY: owned waitable timer handle and optional process-lifetime wake event.
        unsafe {
            if SetWaitableTimer(self.0, &due_100ns, 0, None, None, false).is_err() {
                std::thread::sleep(dur);
                return;
            }
            if let Some(ev) = wake {
                let handles = [self.0, ev];
                let _ = WaitForMultipleObjects(&handles, false, 32);
            } else {
                let _ = WaitForSingleObject(self.0, 32);
            }
        }
    }
}

impl Drop for HighResTimer {
    fn drop(&mut self) {
        // SAFETY: owned waitable timer handle.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

thread_local! {
    static PACER_TIMER: RefCell<Option<HighResTimer>> = RefCell::new(HighResTimer::new());
}

fn wait_until_or_wake(deadline: Instant) {
    let now = Instant::now();
    if deadline <= now {
        return;
    }
    let remaining = deadline - now;
    let margin = Duration::from_micros(450);
    if remaining > margin {
        let coarse = remaining - margin;
        let wake = pacer_wake_handle();
        let waited = PACER_TIMER.with(|cell| {
            let borrow = cell.borrow();
            if let Some(timer) = borrow.as_ref() {
                timer.wait_or_wake(coarse, wake);
                true
            } else {
                false
            }
        });
        if !waited {
            if let Some(ev) = wake {
                let ms = (coarse.as_millis() as u32).max(1);
                // SAFETY: `ev` is a process-lifetime Win32 event handle.
                unsafe {
                    let _ = WaitForSingleObject(ev, ms);
                }
            } else {
                std::thread::sleep(coarse);
            }
        }
        if pacer_wake_handle().is_some() && Instant::now() < deadline - margin {
            return;
        }
    }
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
}

fn wait_fence_reached(fence: &ID3D12Fence, target: u64, timeout: Duration) -> bool {
    let until = Instant::now() + timeout;
    loop {
        // SAFETY: valid D3D12 fence.
        let done = unsafe { fence.GetCompletedValue() };
        if done == u64::MAX {
            return false;
        }
        if fence_reached(done, target) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
}

fn drain_present_retiring(pres_done: u64) {
    let mut retiring = held(&PRESENT_RETIRING);
    retiring.retain(|(value, _)| *value > pres_done);
}

fn clear_present_retiring() {
    held(&PRESENT_RETIRING).clear();
}

static PACER_SHOWING: AtomicBool = AtomicBool::new(false);

fn show_on_swap_presenter(
    host: &Host,
    swap_chain: &IDXGISwapChain3,
    pictures: &Arc<Pictures>,
    window: ([u32; 2], DXGI_FORMAT),
    shown: Shown,
    wait_gen: Option<u64>,
) {
    let mut presenter = held(&SWAP_PRESENTER);
    if let Some(sp) = presenter.as_mut() {
        sp.show_pictures(host, swap_chain, pictures, window, shown, wait_gen);
    }
}

fn flush_kept_on_swap_presenter(
    host: &Host,
    kept: Vec<(IDXGISwapChain3, Arc<Pictures>, ([u32; 2], DXGI_FORMAT), u64)>,
) {
    if kept.is_empty() {
        return;
    }
    let mut presenter = held(&SWAP_PRESENTER);
    let Some(sp) = presenter.as_mut() else { return };
    for (swap_chain, pictures, window, gen_value) in kept {
        sp.show_pictures(host, &swap_chain, &pictures, window, Shown::Kept, Some(gen_value));
    }
}

fn wait_all_fences(gen_target: Option<(ID3D12Fence, u64)>) -> bool {
    let gen_ok = match gen_target {
        Some((fence, target)) => wait_fence_reached(&fence, target, Duration::from_secs(2)),
        None => true,
    };
    let pres_target = {
        let presenter = held(&SWAP_PRESENTER);
        presenter.as_ref().map(|sp| (sp.present_fence.clone(), sp.present_sent))
    };
    let pres_ok = match pres_target {
        Some((fence, target)) => wait_fence_reached(&fence, target, Duration::from_secs(2)),
        None => true,
    };
    gen_ok && pres_ok
}

fn wait_pacer_show_idle() {
    while PACER_SHOWING.load(Acquire) {
        std::thread::sleep(Duration::from_micros(200));
    }
}

impl SwapPresenter {
    /// Records into a recycled present list, waits on `wait_gen` if given, and signals `present_fence`.
    fn run_show(
        &mut self,
        host: &Host,
        wait_gen: Option<u64>,
        record: impl FnOnce(&ID3D12GraphicsCommandList),
    ) -> bool {
        // SAFETY: valid D3D12 fence.
        let finished = unsafe { self.present_fence.GetCompletedValue() };
        if finished == u64::MAX {
            return false;
        }
        drain_present_retiring(finished);
        let Some(index) = Presenting::acquire_list(host, &mut self.present_lists, finished) else {
            return false;
        };
        let own = &mut self.present_lists[index];
        let wait = wait_gen.map(|v| (&self.gen_fence, v));
        // SAFETY: list last submission finished; closed before submit.
        let ran = unsafe {
            (|| -> windows::core::Result<()> {
                own.allocator.Reset()?;
                own.list.Reset(&own.allocator, None)?;
                record(&own.list);
                own.list.Close()?;
                host.run_on_present_queue(&own.list, wait, &self.present_fence, self.present_sent + 1)
            })()
        };
        match ran {
            Ok(()) => {
                self.present_sent += 1;
                own.sent = self.present_sent;
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "frame generation: a present list did not run");
                false
            }
        }
    }

    /// Blits/composites one picture onto the swap chain's current back buffer and calls `Present`.
    fn show_pictures(
        &mut self,
        host: &Host,
        swap_chain: &IDXGISwapChain3,
        pictures: &Arc<Pictures>,
        window: ([u32; 2], DXGI_FORMAT),
        shown: Shown,
        wait_gen: Option<u64>,
    ) {
        if self.swap_chain != *swap_chain {
            self.swap_chain = swap_chain.clone();
        }
        crate::antilag::frame_type(matches!(shown, Shown::Generated(_)));
        let source = match shown {
            Shown::Kept => &pictures.kept,
            Shown::Generated(i) => &pictures.generated[i],
        };
        // SAFETY: our swap chain.
        let back = unsafe {
            let index = self.swap_chain.GetCurrentBackBufferIndex();
            self.swap_chain.GetBuffer::<ID3D12Resource>(index)
        };
        let Ok(back) = back else { return };
        let (size, format) = window;
        let whole = [pictures.made_for.0, pictures.made_for.1] == size
            && !crate::planes::exposure_active()
            && crate::planes::aspect_viewport(size).is_none();
        let amd_ui = crate::fsrfg::proxy() && running() == Some(Generator::Fsr);
        let mut panel = None;
        let ran = self.run_show(host, wait_gen, |list| {
            let mut state = D3D12_RESOURCE_STATE_PRESENT;
            let to = |state: &mut D3D12_RESOURCE_STATES, next: D3D12_RESOURCE_STATES| {
                if *state != next {
                    // SAFETY: open list and current back buffer in `*state`.
                    unsafe { list.ResourceBarrier(&[transition(&back, *state, next)]) };
                    *state = next;
                }
            };
            // SAFETY: open list, back buffer, and textures in rest states.
            unsafe {
                if whole {
                    to(&mut state, D3D12_RESOURCE_STATE_COPY_DEST);
                    list.CopyResource(&back, source);
                }
                if !whole || (!amd_ui && !pictures.over.is_empty()) {
                    to(&mut state, D3D12_RESOURCE_STATE_RENDER_TARGET);
                    if !whole {
                        crate::planes::record(host, list, &back, size, format, source, DXGI_FORMAT(pictures.made_for.2), false);
                    }
                    if !amd_ui {
                        for (plane, viewed) in &pictures.over {
                            crate::planes::record(host, list, &back, size, format, plane, *viewed, true);
                        }
                    }
                }
                if crate::overlay::shown() {
                    to(&mut state, D3D12_RESOURCE_STATE_COPY_DEST);
                    panel = crate::overlay::record(host, list, &back, format, size[0], size[1]);
                }
                to(&mut state, D3D12_RESOURCE_STATE_PRESENT);
            }
        });
        if ran {
            held(&PRESENT_RETIRING).push((self.present_sent, Box::new((pictures.clone(), panel))));
            if amd_ui {
                crate::fsrfg::set_interface(Some(crate::fsrfg::UiPlanes {
                    planes: pictures.over.clone(),
                    size,
                    format,
                    viewport: crate::planes::aspect_viewport(size),
                }));
            }
            self.present();
        }
    }

    fn present(&self) {
        let _zone = mivc_tracy::zone!("frame generation: swap chain Present");
        let start = Instant::now();
        // SAFETY: swap chain whose current back buffer has just been rendered.
        crate::host::presented(unsafe { self.swap_chain.Present(0, crate::host::present_flags()) });
        let elapsed_us = start.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
        LAST_PRESENT_US.store(elapsed_us, Release);
        PRESENTED.fetch_add(1, Relaxed);
    }
}

impl Presenting {
    fn new(host: &Host, swap_chain: &IDXGISwapChain3, window: ([u32; 2], DXGI_FORMAT)) -> Option<Presenting> {
        // SAFETY: plain D3D12 fence creation.
        let gen_fence = unsafe { host.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.ok()?;
        let present_fence = unsafe { host.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.ok()?;
        *held(&SWAP_PRESENTER) = Some(SwapPresenter {
            swap_chain: swap_chain.clone(),
            gen_fence: gen_fence.clone(),
            present_fence: present_fence.clone(),
            present_sent: 0,
            present_lists: Vec::new(),
        });
        LAST_PRESENT_US.store(0, Relaxed);
        Some(Presenting {
            swap_chain: swap_chain.clone(),
            window,
            gen_fence,
            gen_sent: 0,
            gen_lists: Vec::new(),
            gen_retiring: Vec::new(),
            present_fence,
            pictures_pool: Vec::new(),
            feature: None,
            refused: None,
            proxy_rect: None,
            frames: VecDeque::new(),
            last: None,
            gpu_interval: Duration::from_micros(33_333),
            last_gpu_ready: None,
            refresh_hz: display_refresh_hz(swap_chain),
            shown_credit: 0.0,
            shown_avg: 0.0,
            earlier: None,
            anew: true,
            step: Duration::from_micros(33_333),
            failures: 0,
            warp_field: None,
            field_refused: false,
        })
    }

    fn reclaim(&mut self) {
        // SAFETY: valid D3D12 fences.
        let gen_done = unsafe { self.gen_fence.GetCompletedValue() };
        self.gen_retiring.retain(|(value, _)| *value > gen_done);
        let pres_done = unsafe { self.present_fence.GetCompletedValue() };
        drain_present_retiring(pres_done);
    }

    /// Acquires a recycled or new DIRECT command list whose last submission is `<= finished`.
    fn acquire_list(host: &Host, lists: &mut Vec<OwnList>, finished: u64) -> Option<usize> {
        if let Some(i) = lists.iter().position(|l| l.sent <= finished) {
            return Some(i);
        }
        // SAFETY: plain D3D12 command allocator/list creation.
        let made = unsafe {
            (|| -> windows::core::Result<OwnList> {
                let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let list: ID3D12GraphicsCommandList =
                    host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                list.Close()?;
                Ok(OwnList { allocator, list, sent: 0 })
            })()
        };
        match made {
            Ok(list) => {
                lists.push(list);
                Some(lists.len() - 1)
            }
            Err(e) => {
                tracing::warn!(error = %e, "frame generation: no host list");
                None
            }
        }
    }

    /// Records into a recycled generation list, submits on `GRAPHICS`, and signals `gen_fence`.
    fn run_gen(&mut self, host: &Host, record: impl FnOnce(&ID3D12GraphicsCommandList)) -> bool {
        // SAFETY: valid D3D12 fence.
        let finished = unsafe { self.gen_fence.GetCompletedValue() };
        if finished == u64::MAX {
            return false;
        }
        self.gen_retiring.retain(|(value, _)| *value > finished);
        let Some(index) = Self::acquire_list(host, &mut self.gen_lists, finished) else {
            return false;
        };
        let own = &mut self.gen_lists[index];
        // SAFETY: list last submission completed; closed before submit.
        let ran = unsafe {
            (|| -> windows::core::Result<()> {
                own.allocator.Reset()?;
                own.list.Reset(&own.allocator, None)?;
                record(&own.list);
                own.list.Close()?;
                host.run_own(&own.list, &self.gen_fence, self.gen_sent + 1)
            })()
        };
        match ran {
            Ok(()) => {
                self.gen_sent += 1;
                own.sent = self.gen_sent;
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "frame generation: a generation list did not run");
                false
            }
        }
    }

    fn retire_gen(&mut self, thing: Box<dyn std::any::Any + Send>) {
        self.gen_retiring.push((self.gen_sent, thing));
    }

    fn pause_fsr_proxy(&self) {
        if let Some(feature) = &self.feature
            && let Of::Fsr(context) = &feature.of
        {
            context.pause_proxy();
        }
    }

    fn device_removed(&self) -> bool {
        // SAFETY: valid D3D12 fences.
        unsafe { self.gen_fence.GetCompletedValue() == u64::MAX || self.present_fence.GetCompletedValue() == u64::MAX }
    }

    /// Drains queued frames, drops unshown generated pictures, and returns remaining `Kept` frames.
    fn take_kept_frames(&mut self) -> Vec<(IDXGISwapChain3, Arc<Pictures>, ([u32; 2], DXGI_FORMAT), u64)> {
        let mut kept = Vec::new();
        while let Some(frame) = self.frames.pop_front() {
            let skipped = if frame.started {
                frame.waiting.iter().filter(|(_, s)| matches!(s, Shown::Generated(_))).count() as u64
            } else {
                u64::from(frame.each)
            };
            if skipped != 0 {
                DROPPED.fetch_add(skipped, Relaxed);
            }
            let needs_kept = !frame.started || frame.waiting.iter().any(|(_, s)| *s == Shown::Kept);
            if needs_kept {
                LATE.fetch_add(1, Relaxed);
                kept.push((frame.swap_chain, frame.pictures, frame.window, frame.gen_value));
            }
        }
        kept
    }

    /// Returns an idle `Pictures` slot (`Arc::strong_count == 1` under `PRESENTING`) or allocates one.
    fn pictures_for(&mut self, size: [u32; 2], format: DXGI_FORMAT, count: usize, over: &[Over]) -> Option<Arc<Pictures>> {
        self.reclaim();
        let key = (size[0], size[1], format.0);
        let (over_descs, over_for): (Vec<_>, Vec<_>) = over.iter().map(|plane| describe(&plane.0.texture)).unzip();
        self.pictures_pool.retain(|p| {
            Arc::strong_count(p) > 1
                || (p.made_for == key && p.generated.len() == count && p.over_for == over_for)
        });
        if let Some(p) = self.pictures_pool.iter().find(|p| {
            Arc::strong_count(p) == 1
                && p.made_for == key
                && p.generated.len() == count
                && p.over_for == over_for
        }) {
            return Some(p.clone());
        }
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let kept = texture(&desc, PICTURE_REST)?;
        let generated = (0..count).map(|_| texture(&desc, PICTURE_REST)).collect::<Option<Vec<_>>>()?;
        // As the title's, less what only its own use needs: a copy is
        // written by copies and read by the draw.
        let over = over_descs
            .into_iter()
            .zip(over)
            .map(|(mut desc, plane)| {
                desc.Alignment = 0;
                desc.Flags = D3D12_RESOURCE_FLAG_NONE;
                Some((texture(&desc, OVER_REST)?, plane.1))
            })
            .collect::<Option<Vec<_>>>()?;
        let made = Arc::new(Pictures { kept, generated, over, made_for: key, over_for });
        self.pictures_pool.push(made.clone());
        Some(made)
    }
}

/// Makes the feature `made` names (NGX's on `list`).
fn make_feature(list: &ID3D12GraphicsCommandList, made: Made) -> Option<Feature> {
    let _zone = mivc_tracy::zone!("frame generation: make the feature");
    let (picture, render) = (made.picture, made.render);
    // (What the feature takes of the card is in no pool of the account:
    // the system's figures around its making say it.)
    let memory = |when| {
        if let Some(host) = crate::host::host() {
            host.log_video_memory(when);
        }
    };
    memory("right before the frame generation feature is made");
    let of = match made.generator {
        Generator::Dlss => make_ngx(list, picture, render).map(Of::Ngx),
        generator @ (Generator::Fsr | Generator::Ditto) => match crate::fsrfg::Context::make(
            generator.library(),
            [picture.0, picture.1],
            DXGI_FORMAT(picture.2),
            render,
            made.flags,
        ) {
            Ok(context) => Some(Of::Fsr(context)),
            Err(why) => {
                tracing::error!(
                    picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
                    render = format_args!("{}x{}", render[0], render[1]),
                    flags = format_args!("{:#x}", made.flags),
                    "{} frame generation: {why}; the title's frames are presented as they are",
                    generator.name()
                );
                None
            }
        },
        Generator::Mvfg => match crate::mvfg::Context::make([picture.0, picture.1], DXGI_FORMAT(picture.2), render) {
            Ok(context) => Some(Of::Mvfg(context)),
            Err(why) => {
                tracing::error!(
                    picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
                    render = format_args!("{}x{}", render[0], render[1]),
                    "MVFG frame generation: {why}; the title's frames are presented as they are"
                );
                None
            }
        },
    };
    memory("right after the frame generation feature is made");
    let of = of?;
    FEATURES[made.generator.index()].fetch_add(1, Relaxed);
    match &of {
        Of::Ngx(_) => tracing::info!(
            picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
            render = format_args!("{}x{}", render[0], render[1]),
            generated_each = generated_each(),
            "DLSS frame generation: feature made"
        ),
        Of::Fsr(context) => {
            if made.generator == Generator::Fsr {
                *held(&FSR_RUNS) = Some(context.provider.clone());
            }
            tracing::info!(
                picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
                render = format_args!("{}x{}", render[0], render[1]),
                flags = format_args!("{:#x}", made.flags),
                version = %context.provider,
                card_memory_mb = context.memory / (1 << 20),
                "{} frame generation: context made",
                made.generator.name()
            );
        }
        Of::Mvfg(context) => tracing::info!(
            picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
            render = format_args!("{}x{}", render[0], render[1]),
            card_memory_mb = context.memory / (1 << 20),
            generated_each = generated_each(),
            "MVFG frame generation: context made"
        ),
    }
    Some(Feature { of, made_for: made })
}

/// Makes NGX's feature on `list` for pictures of `picture` and inputs of
/// `render`.
fn make_ngx(list: &ID3D12GraphicsCommandList, picture: (u32, u32, i32), render: [u32; 2]) -> Option<NgxFeature> {
    let ngx = crate::dlss::ngx()?;
    let _held = crate::dlss::lock();
    let mut params = std::ptr::null_mut();
    // SAFETY: the export; it writes the map's pointer.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !succeeded(result) || params.is_null() {
        tracing::error!(result = %result_text(result), "DLSS frame generation: no parameter map");
        return None;
    }
    let map = Map { params, layout: ngx.layout };
    map.set_u32(c"CreationNodeMask", 1);
    map.set_u32(c"VisibilityNodeMask", 1);
    map.set_u32(c"Width", picture.0);
    map.set_u32(c"Height", picture.1);
    map.set_u32(c"DLSSG.BackbufferFormat", picture.2 as u32);
    map.set_u32(c"DLSSG.InternalWidth", render[0]);
    map.set_u32(c"DLSSG.InternalHeight", render[1]);
    map.set_u32(c"DLSSG.DynamicResolution", 0);
    crate::mfg::try_unlock_loaded_providers();
    let mut handle = std::ptr::null_mut();
    // SAFETY: an open list of ours, a map of the core's and its out pointer.
    let result = unsafe { (ngx.create)(list.as_raw(), NGX_FEATURE_FRAME_GENERATION, params, &mut handle) };
    crate::mfg::try_unlock_loaded_providers();
    if !succeeded(result) || handle.is_null() {
        // SAFETY: a map from `allocate`.
        unsafe { (ngx.destroy)(params) };
        tracing::error!(
            result = %result_text(result),
            picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
            render = format_args!("{}x{}", render[0], render[1]),
            "DLSS frame generation: the feature could not be made; the title's frames are presented as they are"
        );
        return None;
    }
    Some(NgxFeature { handle: handle as usize, params: params as usize })
}

/// What one of NGX's evaluations is told, besides its index.
struct Evaluation<'a> {
    feature: &'a NgxFeature,
    pictures: &'a Pictures,
    inputs: &'a Inputs,
    view: &'a View,
    reset: bool,
    count: u32,
    /// The colour without the interface (`crate::hudless`), read as
    /// `DLSSG.HUDLess`; none: the input stays empty.
    hudless: Option<&'a ID3D12Resource>,
    /// Frame Warp's rotation field, read as `DLSSG.BidirectionalDistortionField`.
    field: Option<&'a ID3D12Resource>,
    frame_id: u32,
}

/// Evaluates NGX's generated frame `index` (from 1) on `list`; the result
/// code.
fn evaluate(list: &ID3D12GraphicsCommandList, e: &Evaluation, index: u32) -> u32 {
    let Some(ngx) = crate::dlss::ngx() else { return 0xBAD0_0000 };
    let map = Map { params: e.feature.params as *mut Params, layout: ngx.layout };
    let (inputs, view) = (e.inputs, e.view);
    let to_clip = single(&view.to_clip);
    let from_clip = single(&view.from_clip);
    let identity = single(&[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
    let [right, up, forward, at] = view.axes();
    let (width, height) = (inputs.render[0].max(1) as f32, inputs.render[1].max(1) as f32);
    let scale = |v: f32| if v == 0.0 { 1.0 } else { v };
    let _held = crate::dlss::lock();
    map.set_resource(c"DLSSG.Backbuffer", e.pictures.kept.as_raw());
    map.set_resource(c"DLSSG.MVecs", inputs.copies.vectors.as_raw());
    map.set_resource(c"DLSSG.Depth", inputs.copies.depth.as_raw());
    map.set_resource(
        c"DLSSG.HUDLess",
        e.hudless.map_or(std::ptr::null_mut(), |t| t.as_raw() as *mut c_void),
    );
    map.set_resource(c"DLSSG.UI", std::ptr::null_mut());
    map.set_resource(c"DLSSG.UIAlpha", std::ptr::null_mut());
    map.set_resource(
        c"DLSSG.BidirectionalDistortionField",
        e.field.map_or(std::ptr::null_mut(), |t| t.as_raw() as *mut c_void),
    );
    map.set_resource(c"DLSSG.OutputInterpolated", e.pictures.generated[index as usize - 1].as_raw());
    map.set_resource(c"DLSSG.OutputReal", std::ptr::null_mut());
    map.set_resource(c"DLSSG.OutputDisableInterpolation", std::ptr::null_mut());
    map.set_u32(c"DLSSG.BackbufferFrameID", e.frame_id);
    map.set_u32(c"DLSSG.MultiFrameCount", e.count);
    map.set_u32(c"DLSSG.MultiFrameIndex", index);
    map.set_pointer(c"DLSSG.CameraViewToClip", to_clip.as_ptr().cast());
    map.set_pointer(c"DLSSG.ClipToCameraView", from_clip.as_ptr().cast());
    map.set_pointer(c"DLSSG.ClipToLensClip", identity.as_ptr().cast());
    // Leave camera motion to the title's vectors (matching Streamline constants).
    map.set_pointer(c"DLSSG.ClipToPrevClip", identity.as_ptr().cast());
    map.set_pointer(c"DLSSG.PrevClipToClip", identity.as_ptr().cast());
    // The upscaler's jitter is in render pixels; in clip space as the title
    // gives it to its shaders: twice it, with y down, over the size.
    map.set_f32(c"DLSSG.JitterOffsetX", 2.0 * inputs.jitter[0] / width);
    map.set_f32(c"DLSSG.JitterOffsetY", -2.0 * inputs.jitter[1] / height);
    map.set_f32(c"DLSSG.MvecScaleX", scale(inputs.vectors_scale[0]));
    map.set_f32(c"DLSSG.MvecScaleY", scale(inputs.vectors_scale[1]));
    map.set_f32(c"DLSSG.CameraPinholeOffsetX", 0.0);
    map.set_f32(c"DLSSG.CameraPinholeOffsetY", 0.0);
    for (names, v) in [
        ([c"DLSSG.CameraPosX", c"DLSSG.CameraPosY", c"DLSSG.CameraPosZ"], at),
        ([c"DLSSG.CameraUpX", c"DLSSG.CameraUpY", c"DLSSG.CameraUpZ"], up),
        ([c"DLSSG.CameraRightX", c"DLSSG.CameraRightY", c"DLSSG.CameraRightZ"], right),
        ([c"DLSSG.CameraFwdX", c"DLSSG.CameraFwdY", c"DLSSG.CameraFwdZ"], forward),
    ] {
        for (name, value) in names.into_iter().zip(v) {
            map.set_f32(name, value);
        }
    }
    map.set_f32(c"DLSSG.CameraNear", view.near);
    map.set_f32(c"DLSSG.CameraFar", view.far);
    map.set_f32(c"DLSSG.CameraFOV", view.fov);
    map.set_f32(c"DLSSG.CameraAspectRatio", view.aspect);
    map.set_u32(c"DLSSG.ColorBuffersHDR", u32::from(e.pictures.made_for.2 == DXGI_FORMAT_R16G16B16A16_FLOAT.0));
    map.set_u32(c"DLSSG.DepthInverted", u32::from(inputs.depth_inverted));
    map.set_u32(c"DLSSG.CameraMotionIncluded", 1);
    map.set_u32(c"DLSSG.Reset", u32::from(e.reset && index == 1));
    map.set_u32(c"DLSSG.NotRenderingGameFrames", 0);
    map.set_u32(c"DLSSG.OrthoProjection", 0);
    map.set_u32(c"DLSSG.MvecDilated", 0);
    map.set_u32(c"DLSSG.MvecJittered", u32::from(inputs.vectors_jittered));
    map.set_u32(c"DLSSG.MenuDetectionEnabled", 0);
    // The title's textures may be larger than the part a frame uses.
    for (base, size, used) in [
        ([c"DLSSG.MVecsSubrectBaseX", c"DLSSG.MVecsSubrectBaseY"], [c"DLSSG.MVecsSubrectWidth", c"DLSSG.MVecsSubrectHeight"], inputs.vectors_size),
        ([c"DLSSG.DepthSubrectBaseX", c"DLSSG.DepthSubrectBaseY"], [c"DLSSG.DepthSubrectWidth", c"DLSSG.DepthSubrectHeight"], inputs.render),
    ] {
        map.set_u32(base[0], 0);
        map.set_u32(base[1], 0);
        map.set_u32(size[0], used[0]);
        map.set_u32(size[1], used[1]);
    }
    // SAFETY: an open list of ours, a live feature and its map; the
    // matrices the map points to live until the call returns.
    unsafe { (ngx.evaluate)(list.as_raw(), e.feature.handle as *const c_void, map.params, std::ptr::null()) }
}

/// Why a generation failed where NGX's evaluation returned the failure
/// `result`.
fn evaluation_failure(result: u32) -> String {
    format!("an evaluation returned {}", result_text(result))
}

#[cfg(test)]
#[test]
fn a_failed_evaluation_names_its_result() {
    assert!(
        evaluation_failure(0xBAD0_0005)
            .starts_with("an evaluation returned 0xbad00005 (InvalidParameter: ")
    );
}

/// A plane the title lays over its picture (a title texture's host copy)
/// and the format it is read in.
pub(crate) type Over<'a> = (&'a crate::resource::HostTexture, DXGI_FORMAT);

/// Disables `generator` for the rest of the run after repeated evaluation failures.
fn give_up(
    generator: Generator,
    why: std::fmt::Arguments,
    to_try: impl FnOnce() -> Option<String>,
) {
    let why = why.to_string();
    if GAVE_UP[generator.index()].set(why.clone()).is_ok() {
        let named = ASKED_GENERATOR.load(Relaxed) != 0;
        tracing::error!(
            "{}",
            give_up_line(generator, &why, named, to_try().as_deref())
        );
    }
}

/// Formats the permanent fallback diagnostic message for `generator`.
fn give_up_line(generator: Generator, why: &str, named: bool, to_try: Option<&str>) -> String {
    let after = if named {
        "the title's frames are presented as they are"
    } else {
        "the other generator takes over where it can"
    };
    let to_try = to_try.map_or(String::new(), |what| format!("\n  to try: {what}"));
    format!(
        "{} frame generation is off for the rest of the run: {why}; {after}{to_try}",
        generator.name()
    )
}

/// Whether a generator is given up for the run, now that `failures` of its
/// generations failed in a row.
fn gives_up(failures: u32) -> bool {
    failures >= FAILURES_TO_GIVE_UP
}

/// Why a generator is given up after failures in a row, the last of them
/// for `why`.
fn failures_in_a_row(why: &str) -> String {
    format!("{FAILURES_TO_GIVE_UP} generations failed in a row, the last: {why}")
}

/// Returns troubleshooting advice when DLSS FG is disabled after repeated failures.
fn to_try(
    generator: Generator,
    folder_named: bool,
    dlssg_version: impl FnOnce() -> String,
) -> Option<String> {
    (generator == Generator::Dlss).then(|| {
        format!(
            "another version of nvngx_dlssg.dll in {} ({}), or another generator: \
             MIVC_FRAME_GENERATOR=fsr, mvfg or ditto, or the layer's menu (with none named, FSR takes over where it \
             can)",
            models_place(folder_named),
            dlssg_version()
        )
    })
}

#[cfg(test)]
mod give_up_tests {
    use super::{
        FAILURES_TO_GIVE_UP, Generator, failures_in_a_row, give_up_line, gives_up, to_try,
    };

    #[test]
    fn a_generator_is_given_up_at_the_eighth_failure_in_a_row() {
        assert_eq!(FAILURES_TO_GIVE_UP, 8);
        assert!((0..8).all(|failures| !gives_up(failures)));
        assert!(gives_up(8) && gives_up(9));
    }

    #[test]
    fn the_reason_names_the_count_and_the_last_failure() {
        let why =
            failures_in_a_row("an evaluation returned 0xbad00005 (InvalidParameter: a parameter)");
        assert_eq!(
            why,
            "8 generations failed in a row, the last: an evaluation returned 0xbad00005 (InvalidParameter: a parameter)"
        );
    }

    #[test]
    fn what_to_try_is_said_for_dlss_with_the_models_version_and_the_other_generators() {
        let said = to_try(Generator::Dlss, true, || {
            "the nvngx_dlssg.dll loaded is version 310.2.1.0".to_owned()
        })
        .expect("advice");
        assert!(
            said.starts_with(
                "another version of nvngx_dlssg.dll in the model folder MIVC_DLSS_PATH (the nvngx_dlssg.dll loaded \
                 is version 310.2.1.0), or another generator"
            ),
            "{said}"
        );
        assert!(
            said.contains("with none named, FSR takes over where it can"),
            "{said}"
        );
        assert!(
            said.contains("MIVC_FRAME_GENERATOR=fsr, mvfg or ditto"),
            "{said}"
        );
    }

    #[test]
    fn without_a_model_folder_what_to_try_names_the_programs_own() {
        let said = to_try(Generator::Dlss, false, || {
            "its version is not known".to_owned()
        })
        .expect("advice");
        assert!(
            said.starts_with(
                "another version of nvngx_dlssg.dll in MiamiViceRuntime.exe's folder, as MIVC_DLSS_PATH names no model folder (its \
                 version is not known), or another generator"
            ),
            "{said}"
        );
    }

    #[test]
    fn nothing_to_try_is_said_for_the_other_generators_and_no_file_is_read() {
        for generator in [Generator::Fsr, Generator::Mvfg, Generator::Ditto] {
            assert_eq!(
                to_try(generator, true, || panic!("the version was asked for")),
                None,
                "{generator:?}"
            );
        }
    }

    #[test]
    fn the_line_says_the_generator_why_and_what_follows() {
        assert_eq!(
            give_up_line(Generator::Fsr, "no fence", false, None),
            "FSR frame generation is off for the rest of the run: no fence; the other generator takes over where it can"
        );
        assert_eq!(
            give_up_line(Generator::Dlss, "no fence", true, None),
            "DLSS frame generation is off for the rest of the run: no fence; the title's frames are presented as they are"
        );
    }

    #[test]
    fn what_to_try_is_on_a_second_indented_line() {
        let line = give_up_line(
            Generator::Dlss,
            "8 failed, the last: 0xbad00005",
            true,
            Some("another model"),
        );
        let lines: Vec<&str> = line.lines().collect();
        assert_eq!(lines.len(), 2, "{line}");
        assert!(
            lines[0].contains("0xbad00005") && lines[0].ends_with("presented as they are"),
            "{line}"
        );
        assert_eq!(lines[1], "  to try: another model");
    }
}

/// Inputs gathered so far are let go: no present takes them.
fn forget_inputs() {
    {
        let mut pending = held(&PENDING);
        pending.clear();
        PENDING_ANY.store(false, Relaxed);
    }
    *held(&SUBMITTED) = None;
    *held(&COPIES) = None;
}

/// Applies `wanted` generator and count at a title present, flushing or initializing state.
fn switch<'a>(
    mut presenting: MutexGuard<'a, Option<Presenting>>,
    host: &Host,
    swap_chain: &IDXGISwapChain3,
    window: ([u32; 2], DXGI_FORMAT),
    (generator, wanted): (Generator, u32),
) -> Option<(u32, MutexGuard<'a, Option<Presenting>>)> {
    let current = generated_each();
    if wanted == current && (wanted == 0 || running() == Some(generator)) {
        return (wanted != 0).then_some((current, presenting));
    }
    if wanted == 0 {
        let (kept, gen_target) = if let Some(mut p) = presenting.take() {
            p.pause_fsr_proxy();
            (p.take_kept_frames(), Some((p.gen_fence.clone(), p.gen_sent)))
        } else {
            (Vec::new(), None)
        };
        drop(presenting);
        wake_pacer();
        WAITING.notify_all();
        wait_pacer_show_idle();
        flush_kept_on_swap_presenter(host, kept);
        let _ = wait_all_fences(gen_target);
        *held(&SWAP_PRESENTER) = None;
        clear_present_retiring();
        LAST_PRESENT_US.store(0, Relaxed);
        forget_inputs();
        GENERATED_EACH.store(0, Relaxed);
        RUNNING.store(0, Relaxed);
        tracing::info!("frame generation: off; the title's frames are presented as they are");
        return None;
    }
    match presenting.as_mut() {
        Some(p) => {
            if crate::fsrfg::proxy() {
                p.pause_fsr_proxy();
            }
            p.anew = true;
            p.earlier = None;
            p.failures = 0;
        }
        None => {
            forget_inputs();
            let Some(made) = Presenting::new(host, swap_chain, window) else {
                give_up(generator, format_args!("no fence"), || None);
                return None;
            };
            *presenting = Some(made);
            static PACER: Once = Once::new();
            PACER.call_once(|| {
                let _ = std::thread::Builder::new().name("mivc-frame-pacer".into()).spawn(pacer);
            });
        }
    }
    GENERATED_EACH.store(wanted, Relaxed);
    RUNNING.store(generator.index() as u32 + 1, Relaxed);
    tracing::info!(
        generated_each = wanted,
        present_queue = host.has_present_queue(),
        "{} frame generation: on, {wanted} generated to each frame of the title ({}x)",
        generator.name(),
        wanted + 1
    );
    Some((wanted, presenting))
}

fn flush_and_step_aside(
    mut presenting: MutexGuard<'_, Option<Presenting>>,
    host: &Host,
    counter: &AtomicU64,
    amd_path: bool,
) -> bool {
    let (kept, gen_target) = if let Some(p) = presenting.as_mut() {
        if amd_path {
            p.pause_fsr_proxy();
        }
        p.anew = true;
        p.earlier = None;
        (p.take_kept_frames(), Some((p.gen_fence.clone(), p.gen_sent)))
    } else {
        (Vec::new(), None)
    };
    drop(presenting);
    wake_pacer();
    WAITING.notify_all();
    wait_pacer_show_idle();
    flush_kept_on_swap_presenter(host, kept);
    let _ = wait_all_fences(gen_target);
    counter.fetch_add(1, Relaxed);
    false
}

/// Presents `shown` with `over` planes, queuing generated frames when FG is active.
pub(crate) fn present(
    host: &Host,
    swap_chain: &IDXGISwapChain3,
    shown: &crate::resource::HostTexture,
    over: &[Over],
    size: [u32; 2],
    window: [u32; 2],
    format: DXGI_FORMAT,
    plain: bool,
) -> bool {
    let hudless = crate::hudless::presented(&shown.texture);
    if crate::xefg::presents() {
        let _ = hudless;
        return false;
    }
    let target = wanted();
    if target.1 == 0 && generated_each() == 0 {
        return false;
    }
    if generated_each() != 0 {
        crate::antilag::end_of_rendering();
    }
    let presenting = held(&PRESENTING);
    let _zone = mivc_tracy::zone!("frame generation: present");
    let Some((each, mut presenting)) = switch(presenting, host, swap_chain, (window, format), target) else {
        return false;
    };
    let generator = target.0;
    let amd_path = generator == Generator::Fsr && crate::fsrfg::proxy();
    let Some(p) = presenting.as_mut() else { return false };
    if p.swap_chain != *swap_chain {
        p.swap_chain = swap_chain.clone();
    }
    if p.device_removed() {
        p.frames.clear();
        p.last_gpu_ready = None;
        p.anew = true;
        p.earlier = None;
        wake_pacer();
        WAITING.notify_all();
        return false;
    }
    p.window = (window, format);
    TITLE_FRAMES.fetch_add(1, Relaxed);
    let now = Instant::now();
    if let Some(last) = p.last.replace(now) {
        p.step = now.duration_since(last);
    }
    let inputs = take_submitted();
    if plain {
        return flush_and_step_aside(presenting, host, &STEPPED_ASIDE, amd_path);
    }
    let Some(inputs) = inputs else {
        return flush_and_step_aside(presenting, host, &NO_INPUTS, amd_path);
    };
    let Some(view) = inputs.camera.as_ref().and_then(|camera| View::of(camera, &inputs)) else {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                camera = ?inputs.camera,
                planes = ?inputs.planes,
                fov = inputs.fov,
                "frame generation: the title's viewport record is not the camera of its upscaler dispatch (no \
                 record, axes not of length one and at right angles, or other planes or field of view); such frames \
                 are presented as they are (said once; counted)"
            );
        }
        return flush_and_step_aside(presenting, host, &NO_CAMERA, amd_path);
    };
    {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::debug!(
                camera = ?inputs.camera,
                render = format_args!("{}x{}", inputs.render[0], inputs.render[1]),
                motion_vectors = format_args!("{}x{} scale {} {}", inputs.vectors_size[0], inputs.vectors_size[1], inputs.vectors_scale[0], inputs.vectors_scale[1]),
                jitter = format_args!("{} {}", inputs.jitter[0], inputs.jitter[1]),
                depth_inverted = inputs.depth_inverted,
                picture = format_args!("{}x{} format {}", size[0], size[1], format.0),
                window = format_args!("{}x{}", window[0], window[1]),
                planes_over = over.len(),
                "frame generation: the first frame with inputs"
            );
        }
    }
    let failed = &FAILED[generator.index()];
    // Under AMD's swap chain the colour input is the composited back buffer:
    // the context is sized to it and generates in the scene's rectangle.
    let proxy_viewport = if amd_path { crate::planes::aspect_viewport(window) } else { None };
    let (display_size, rect) = crate::fsrfg::frame_geometry(size, amd_path.then_some(window), proxy_viewport);
    let picture = (display_size[0], display_size[1], format.0);
    let wanted = Made {
        generator,
        picture,
        render: inputs.render,
        flags: match generator {
            Generator::Dlss | Generator::Mvfg => 0,
            Generator::Fsr | Generator::Ditto => {
                crate::fsrfg::flags(inputs.depth_inverted, inputs.vectors_jittered, inputs.vectors_at_output, format)
            }
        },
    };
    if p.refused == Some(wanted) {
        return flush_and_step_aside(presenting, host, failed, amd_path);
    }
    let finished = if amd_path { crate::fsrfg::finish_interface() } else { Ok(()) };
    if let Err(result) = finished {
        give_up(
            generator,
            format_args!("AMD's swap chain could not finish the frame before (FidelityFX {result})"),
            || None,
        );
        return flush_and_step_aside(presenting, host, failed, amd_path);
    }
    let count = if amd_path { 0 } else { each as usize };
    let Some(pictures) = p.pictures_for(size, format, count, over) else {
        give_up(
            generator,
            format_args!("no textures for the generated frames"),
            || None,
        );
        return flush_and_step_aside(presenting, host, failed, amd_path);
    };
    let mut feature = p.feature.clone().filter(|f| f.made_for == wanted);
    if amd_path && feature.is_none() {
        p.pause_fsr_proxy();
    }
    let proxy_rect_changed = amd_path && p.proxy_rect != Some(rect);
    let reset = p.anew || inputs.reset || p.earlier.is_none() || proxy_rect_changed || (amd_path && feature.is_none());
    let mut made = None;
    let mut failure: Option<String> = None;
    let raw_swap_chain = p.swap_chain.as_raw();
    let frame_ms = p.step.as_secs_f32() * 1000.0;
    // Hudless copy is only needed when overlays are empty and not on AMD's proxy path.
    let hudless = if over.is_empty() && !amd_path { hudless } else { None };
    // Only DLSS-G reads a distortion field; the other generators keep the plain warp.
    let warp_path = if amd_path || size != window || !crate::framewarp::with_fg_active() {
        None
    } else if generator == Generator::Dlss {
        crate::framewarp::generation_path(p.field_refused)
    } else {
        Some(crate::framewarp::WarpPath::FrameGeneration)
    };
    if crate::framewarp::active() && warp_path.is_none() {
        use crate::framewarp::WarpState::{BlockedByFg, FieldRefused};
        crate::framewarp::note(if p.field_refused && generator == Generator::Dlss { FieldRefused } else { BlockedByFg });
    }
    let mut fw_work = crate::framewarp::WarpWork::default();
    let mut field = p.warp_field.take();
    let (mut field_recorded, mut field_failed) = (false, false);
    let ran = p.run_gen(host, |list| {
        if feature.is_none() {
            made = Some(make_feature(list, wanted).map(Arc::new));
            feature = made.clone().flatten();
        }
        // SAFETY: open list; title textures are bracketed for copy-source and our resources stay in rest state.
        unsafe {
            let target = warp_path.and_then(|path| {
                let fw_in = crate::framewarp::WarpFrameInputs {
                    depth: inputs.copies.depth.clone(),
                    depth_size: inputs.render,
                    depth_inverted: inputs.depth_inverted,
                    reset,
                    view,
                    consumed: inputs.consumed,
                };
                crate::framewarp::record_warp(host, list, shown, window, format, &fw_in, path, &mut fw_work)
            });
            // After the first warp, still frames get a zero field; an old rotation is never reused.
            if warp_path == Some(crate::framewarp::WarpPath::RotationField) && (target.is_some() || field.is_some()) {
                let old = field.as_ref().map(|f| f.texture.clone());
                match crate::framewarp::field::Field::ensure(&mut field, &host.device, window) {
                    Ok(()) => {
                        if let Some(f) = field.as_ref().filter(|f| old.as_ref() != Some(&f.texture)) {
                            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
                            crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &heap, &f.texture);
                        }
                        drop(old);
                        let scale = inputs.vectors_scale.map(|v| if v == 0.0 { 1.0 } else { v });
                        field_recorded = field.as_ref().is_some_and(|f| f.record(list, &view, &target.unwrap_or(view), scale));
                        field_failed = !field_recorded;
                    }
                    Err(error) => {
                        tracing::warn!(%error, "frame warp: could not create the DLSS-G distortion field");
                        field_failed = true;
                    }
                }
            }
            let fw_src = fw_work.output.as_ref().filter(|_| use_warped_picture(warp_path, target.is_some(), field_recorded));
            let (mut read, mut unread) = if fw_src.is_none() {
                crate::barriers::bracket(shown, crate::barriers::ACCESS_COPY_SOURCE)
            } else {
                Default::default()
            };
            for plane in over {
                let (there, from) = crate::barriers::bracket(plane.0, crate::barriers::ACCESS_COPY_SOURCE);
                read.extend(there);
                unread.extend(from);
            }
            crate::barriers::record_textures(list, &read);
            list.ResourceBarrier(&[transition(&pictures.kept, PICTURE_REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
            list.CopyResource(&pictures.kept, fw_src.unwrap_or(&shown.texture));
            if let (Some(warped), Some(hudless_tex)) = (fw_src, &hudless) {
                list.CopyResource(hudless_tex, warped);
            }
            for ((ours, _), plane) in pictures.over.iter().zip(over) {
                list.ResourceBarrier(&[transition(ours, OVER_REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
                list.CopyResource(ours, &plane.0.texture);
                list.ResourceBarrier(&[transition(ours, D3D12_RESOURCE_STATE_COPY_DEST, OVER_REST)]);
            }
            crate::barriers::record_textures(list, &unread);
            list.ResourceBarrier(&[transition(
                &pictures.kept,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )]);
            if let Some(feature) = &feature {
                let to_write: Vec<_> = pictures
                    .generated
                    .iter()
                    .map(|g| transition(g, PICTURE_REST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS))
                    .collect();
                if !to_write.is_empty() {
                    list.ResourceBarrier(&to_write);
                }
                // The colour without the interface, read by the evaluation
                // (ours, a copy's destination at rest).
                if let Some(hudless) = &hudless {
                    list.ResourceBarrier(&[transition(
                        hudless,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                    )]);
                }
                match &feature.of {
                    Of::Ngx(ngx) => {
                        static FRAME_ID: AtomicU32 = AtomicU32::new(1);
                        let frame_id = FRAME_ID.fetch_add(1, Relaxed);
                        let evaluation = Evaluation {
                            feature: ngx,
                            pictures: &pictures,
                            inputs: &inputs,
                            view: &view,
                            reset,
                            count: each,
                            hudless: hudless.as_ref(),
                            field: field.as_ref().filter(|_| field_recorded).map(|f| &f.texture),
                            frame_id,
                        };
                        for index in 1..=each {
                            if index > 1 {
                                let uav = windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER {
                                    Type: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_TYPE_UAV,
                                    Flags: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_FLAG_NONE,
                                    Anonymous: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_0 {
                                        UAV: std::mem::ManuallyDrop::new(windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_UAV_BARRIER {
                                            pResource: std::mem::ManuallyDrop::new(None),
                                        }),
                                    },
                                };
                                list.ResourceBarrier(&[uav]);
                            }
                            let result = evaluate(list, &evaluation, index);
                            if !succeeded(result) {
                                failure = Some(evaluation_failure(result));
                                break;
                            }
                        }
                    }
                    Of::Fsr(context) => {
                        // DittoSR writes the full image, so feed hudless and re-overlay UI via `mvfg::interface`.
                        let bare = hudless.as_ref().filter(|h| {
                            context.library() == crate::ffx::Library::Ditto && crate::mvfg::interface_ready() && {
                                let (a, b) = (h.GetDesc(), pictures.kept.GetDesc());
                                (a.Width, a.Height, a.Format) == (b.Width, b.Height, b.Format)
                            }
                        });
                        let [right, up, forward, position] = view.axes();
                        let frame = crate::fsrfg::Frame {
                            swap_chain: raw_swap_chain,
                            depth: &inputs.copies.depth,
                            vectors: &inputs.copies.vectors,
                            picture: bare.unwrap_or(&pictures.kept),
                            output: pictures.generated.first(),
                            rect,
                            format,
                            render: inputs.render,
                            jitter: inputs.jitter,
                            vectors_scale: inputs.vectors_scale,
                            planes: inputs.planes,
                            fov: inputs.fov,
                            frame_ms,
                            reset,
                            position,
                            up,
                            right,
                            forward,
                            hudless: hudless.as_ref(),
                        };
                        failure = context.generate(list, &frame).err();
                        if let (None, Some(bare)) = (&failure, bare) {
                            let generated = &pictures.generated[..1];
                            if let Err(why) = crate::mvfg::interface(list, &pictures.kept, bare, generated, size, format) {
                                static SAID: AtomicBool = AtomicBool::new(false);
                                if !SAID.swap(true, Relaxed) {
                                    tracing::warn!("DittoSR frame generation: the interface not put back ({why})");
                                }
                            }
                        }
                    }
                    Of::Mvfg(context) => {
                        let bare = hudless.as_ref().filter(|h| {
                            crate::mvfg::interface_ready() && {
                                let (a, b) = (h.GetDesc(), pictures.kept.GetDesc());
                                (a.Width, a.Height, a.Format) == (b.Width, b.Height, b.Format)
                            }
                        });
                        let frame = crate::mvfg::Frame {
                            depth: &inputs.copies.depth,
                            vectors: &inputs.copies.vectors,
                            picture: bare.unwrap_or(&pictures.kept),
                            outputs: &pictures.generated,
                            size,
                            format,
                            render: inputs.vectors_size,
                            vectors_scale: inputs.vectors_scale,
                            planes: inputs.planes,
                            depth_inverted: inputs.depth_inverted,
                            reset,
                        };
                        failure = context.generate(list, &frame).err();
                        if let (None, Some(bare)) = (&failure, bare) {
                            if let Err(why) = crate::mvfg::interface(list, &pictures.kept, bare, &pictures.generated, size, format) {
                                static SAID: AtomicBool = AtomicBool::new(false);
                                if !SAID.swap(true, Relaxed) {
                                    tracing::warn!("MVFG frame generation: the interface not put back ({why})");
                                }
                            }
                        }
                    }
                }
                let to_show: Vec<_> = pictures
                    .generated
                    .iter()
                    .map(|g| transition(g, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, PICTURE_REST))
                    .collect();
                if !to_show.is_empty() {
                    list.ResourceBarrier(&to_show);
                }
                if let Some(hudless) = &hudless {
                    list.ResourceBarrier(&[transition(
                        hudless,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    )]);
                }
            }
            list.ResourceBarrier(&[transition(&pictures.kept, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, PICTURE_REST)]);
        }
    });
    // What the generation list names, until `gen_fence` passes.
    let gen_value = p.gen_sent;
    let field_used = field.as_ref().filter(|_| field_recorded).cloned();
    p.retire_gen(Box::new((pictures.clone(), inputs.copies.clone(), feature.clone(), hudless.clone(), fw_work, field_used)));
    if field_failed {
        p.field_refused = true;
        crate::framewarp::note(crate::framewarp::WarpState::FieldRefused);
        tracing::warn!("frame warp: distortion field unavailable, leaving DLSS-G unwarped until resize");
    } else {
        p.warp_field = field;
    }
    if shown.rest().is_some() {
        p.retire_gen(Box::new(shown.texture.clone()));
    }
    match made {
        Some(Some(new)) => {
            if let Some(old) = p.feature.replace(new) {
                p.retire_gen(Box::new(old));
            }
        }
        Some(None) => p.refused = Some(wanted),
        None => {}
    }
    if !ran {
        give_up(
            generator,
            format_args!("a list of ours did not run"),
            || None,
        );
        return flush_and_step_aside(presenting, host, failed, amd_path);
    }
    if feature.is_none() || failure.is_some() {
        if let Some(why) = failure {
            static SAID: [AtomicBool; 4] = [const { AtomicBool::new(false) }; 4];
            if !SAID[generator.index()].swap(true, Relaxed) {
                tracing::error!(
                    "{} frame generation: {why}; the frame is presented as it is (said once; counted)",
                    generator.name()
                );
            }
            p.failures += 1;
            if gives_up(p.failures) {
                give_up(
                    generator,
                    format_args!("{}", failures_in_a_row(&why)),
                    || {
                        to_try(
                            generator,
                            crate::dlss::model_folder().is_some(),
                            dlssg_version,
                        )
                    },
                );
            }
        }
        if amd_path {
            return flush_and_step_aside(presenting, host, failed, amd_path);
        }
        failed.fetch_add(1, Relaxed);
        let kept = p.take_kept_frames();
        let win = p.window;
        p.anew = true;
        p.earlier = None;
        drop(presenting);
        wake_pacer();
        WAITING.notify_all();
        wait_pacer_show_idle();
        flush_kept_on_swap_presenter(host, kept);
        show_on_swap_presenter(host, swap_chain, &pictures, win, Shown::Kept, Some(gen_value));
        return true;
    }
    p.failures = 0;
    p.anew = false;
    p.earlier = Some(view);
    RESETS.fetch_add(u64::from(reset), Relaxed);
    GENERATED[generator.index()].fetch_add(u64::from(each), Relaxed);
    if amd_path {
        if proxy_rect_changed {
            tracing::info!(source = ?size, back_buffer = ?display_size, ?rect, "FSR frame generation: AMD's swap chain input geometry");
        }
        p.proxy_rect = Some(rect);
        let win = p.window;
        drop(presenting);
        show_on_swap_presenter(host, swap_chain, &pictures, win, Shown::Kept, Some(gen_value));
        return true;
    }
    if p.frames.len() >= MAX_QUEUED_FRAMES {
        let now = Instant::now();
        // Only compress the excess oldest frame(s) beyond MAX_QUEUED_FRAMES - 1 so newer frames stay full-rate.
        let excess = p.frames.len() + 1 - MAX_QUEUED_FRAMES;
        for frame in p.frames.iter_mut().take(excess) {
            if !frame.started {
                if frame.each != 0 {
                    DROPPED.fetch_add(u64::from(frame.each), Relaxed);
                    LATE.fetch_add(1, Relaxed);
                    frame.each = 0;
                }
            } else {
                let before = frame.waiting.len();
                frame.waiting.retain(|(_, s)| *s == Shown::Kept);
                let skipped = before.saturating_sub(frame.waiting.len()) as u64;
                if skipped != 0 {
                    DROPPED.fetch_add(skipped, Relaxed);
                }
                if let Some((due, _)) = frame.waiting.front_mut()
                    && *due > now
                {
                    *due = now;
                    LATE.fetch_add(1, Relaxed);
                }
            }
        }
        while p.frames.len() >= MAX_STALLED_FRAMES {
            let _ = p.frames.pop_front();
        }
    }
    p.frames.push_back(PendingFrame {
        swap_chain: swap_chain.clone(),
        pictures,
        window: p.window,
        gen_value,
        each,
        started: false,
        waiting: VecDeque::new(),
    });
    drop(presenting);
    wake_pacer();
    WAITING.notify_all();
    true
}

/// Drains queued FG work before swap-chain buffer resize; returns `true` iff both fences drained.
pub(crate) fn before_resize() -> bool {
    let (gen_target, dropped) = {
        let mut presenting = held(&PRESENTING);
        let Some(p) = presenting.as_mut() else {
            drop(presenting);
            wake_pacer();
            WAITING.notify_all();
            wait_pacer_show_idle();
            return wait_all_fences(None);
        };
        let mut dropped = 0u64;
        for frame in p.frames.drain(..) {
            dropped += if frame.started {
                frame.waiting.iter().filter(|(_, s)| matches!(s, Shown::Generated(_))).count() as u64
            } else {
                u64::from(frame.each)
            };
        }
        p.last_gpu_ready = None;
        p.pause_fsr_proxy();
        p.anew = true;
        p.earlier = None;
        p.field_refused = false;
        (Some((p.gen_fence.clone(), p.gen_sent)), dropped)
    };
    if dropped != 0 {
        DROPPED.fetch_add(dropped, Relaxed);
    }
    wake_pacer();
    WAITING.notify_all();
    wait_pacer_show_idle();
    crate::framewarp::clear_field_refused();
    wait_all_fences(gen_target)
}

/// True iff `completed` has reached `target` and is not D3D12's device-removed sentinel (`u64::MAX`).
fn fence_reached(completed: u64, target: u64) -> bool {
    completed != u64::MAX && completed >= target
}

/// Smooths GPU-to-GPU step with upward hitch damping (single spikes won't stretch pacing).
fn smooth_gpu_interval(current: Duration, last_ready: Option<Instant>, now: Instant) -> Duration {
    match last_ready {
        None => current,
        Some(prev) => {
            let step = clamp_step(now.saturating_duration_since(prev));
            if step > current {
                let capped_up = step.min(current * 3 / 2);
                (current * 7 + capped_up) / 8
            } else {
                (current * 3 + step) / 4
            }
        }
    }
}

fn should_skip_generated_for_backpressure_with(
    tearing: bool,
    last_present_us: u64,
    queued_frames: usize,
) -> bool {
    if tearing {
        return false;
    }
    (queued_frames >= MAX_QUEUED_FRAMES && last_present_us >= BACKPRESSURE_QUEUE_PRESENT_US)
        || last_present_us >= BACKPRESSURE_STALL_US
}

/// True only when non-tearing `Present` sustains multi-vblank blocking or saturates 3+ queued frames.
fn should_skip_generated_for_backpressure(last_present_us: u64, queued_frames: usize) -> bool {
    let tearing = crate::host::present_flags().0 == DXGI_PRESENT_ALLOW_TEARING.0;
    should_skip_generated_for_backpressure_with(tearing, last_present_us, queued_frames)
}

/// Builds the `shows` picked slots of `Generated(0..each)` + `Kept`, spaced by `gpu_interval / (each + 1)`.
fn build_frame_schedule(shown_at: Instant, gpu_interval: Duration, each: u32, shows: u32) -> VecDeque<(Instant, Shown)> {
    let step = gpu_interval / (each.max(1) + 1);
    picked_slots(each, shows)
        .map(|j| (shown_at + step * j, if j == each { Shown::Kept } else { Shown::Generated(j as usize) }))
        .collect()
}

/// The `shows` of a title frame's `each + 1` picture slots (slot `each` is `Kept`): spread evenly, `Kept` last.
fn picked_slots(each: u32, shows: u32) -> impl Iterator<Item = u32> {
    let (all, shows) = (each + 1, shows.clamp(1, each + 1));
    (1..=shows).map(move |i| (i * all).div_ceil(shows) - 1)
}

/// Timing noise forgiven when a frame's fit to the refresh is near a whole number of pictures.
const REFRESH_SLACK: f64 = 0.03;

/// Pictures a frame shows when the display takes `fit` in its time: `fit` near a whole number shows it,
/// otherwise `credit` carries the fraction on. Always 1 to `all`.
fn refresh_share(credit: &mut f64, fit: f64, all: u32) -> u32 {
    let near = fit.round();
    if near >= 1.0 && (fit - near).abs() <= REFRESH_SLACK * near {
        *credit = 0.0;
        return (near as u32).clamp(1, all);
    }
    *credit = (*credit + fit).min(f64::from(all));
    let n = (*credit as u32).clamp(1, all);
    *credit = (*credit - f64::from(n)).max(0.0);
    n
}

impl Presenting {
    /// Pictures this title frame shows: all `each + 1`, or as many as the display's refresh takes over `interval`.
    fn fit_to_refresh(&mut self, interval: Duration, each: u32) -> u32 {
        let all = each + 1;
        let shows = match self.refresh_hz {
            0 => all,
            hz => refresh_share(&mut self.shown_credit, interval.as_secs_f64() * f64::from(hz), all),
        };
        let n = f64::from(shows);
        self.shown_avg = if self.shown_avg == 0.0 { n } else { self.shown_avg + (n - self.shown_avg) * 0.1 };
        SHOWN_TENTHS.store((self.shown_avg * 10.0).round() as u32, Relaxed);
        shows
    }
}

/// The current refresh of the monitor showing `swap_chain`'s window (0: not known).
fn display_refresh_hz(swap_chain: &IDXGISwapChain3) -> u32 {
    use windows::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST,
        MONITORINFOEXW, MonitorFromWindow,
    };
    // SAFETY: plain queries on the swap chain's window and its monitor, into local structs.
    let found = unsafe {
        (|| {
            let hwnd = swap_chain.GetHwnd().ok()?;
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info.monitorInfo).as_bool().then_some(())?;
            let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
            let name = windows::core::PCWSTR(info.szDevice.as_ptr());
            EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode).as_bool().then_some(mode.dmDisplayFrequency)
        })()
    };
    // 0 and 1 stand for the hardware's default refresh, which is not known here.
    let capped = mivc_core::env("MIVC_FG_REFRESH_CAP").is_ok_and(|v| v == "1");
    let hz = found.filter(|&hz| capped && hz > 1).unwrap_or(0);
    REFRESH_HZ.store(hz, Relaxed);
    tracing::info!(refresh_hz = hz, "frame generation: shown pictures held to the display refresh");
    hz
}

/// Clamps a measured title frame step before smoothing into `Presenting::gpu_interval`.
fn clamp_step(step: Duration) -> Duration {
    step.clamp(Duration::from_millis(4), Duration::from_millis(160))
}

#[cfg(test)]
/// Caps `pacer()`'s anchor fence-wait shift to keep `Kept` ahead of the next title present.
fn anchor_wait_cap(interval: Duration, each: u32) -> Duration {
    let slot = interval / (each.max(1) + 1);
    let margin = Duration::from_millis(1).min(slot / 4);
    slot.saturating_sub(margin)
}

/// Dedicated pacer thread: never holds `PRESENTING` across fence waits, timer waits, or `Present()`.
fn pacer() {
    crate::host::frame_thread();
    crate::host::raise_critical_thread_priority();
    let Some(host) = crate::host::host() else { return };
    // SAFETY: plain auto-reset Win32 event.
    let gen_event = unsafe { CreateEventW(None, false, false, None) }.ok();
    let mut presenting = held(&PRESENTING);
    loop {
        let Some(p) = presenting.as_mut() else {
            presenting = WAITING.wait(presenting).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        let Some(front) = p.frames.front() else {
            presenting = WAITING.wait(presenting).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        if !front.started {
            let gen_value = front.gen_value;
            let fence = p.gen_fence.clone();
            // SAFETY: valid D3D12 fence.
            let completed = unsafe { fence.GetCompletedValue() };
            if completed == u64::MAX {
                p.frames.clear();
                p.last_gpu_ready = None;
                WAITING.notify_all();
                continue;
            }
            if completed < gen_value {
                drop(presenting);
                if let Some(ev) = gen_event {
                    // SAFETY: `fence` and `ev` are valid; bounded 2 ms wait.
                    unsafe {
                        if fence.SetEventOnCompletion(gen_value, ev).is_ok() {
                            let _ = WaitForSingleObject(ev, 2);
                        } else {
                            std::thread::sleep(Duration::from_micros(500));
                        }
                    }
                } else {
                    std::thread::sleep(Duration::from_micros(500));
                }
                presenting = held(&PRESENTING);
                continue;
            }
            let gpu_now = Instant::now();
            p.gpu_interval = smooth_gpu_interval(p.gpu_interval, p.last_gpu_ready.replace(gpu_now), gpu_now);
            let interval = p.gpu_interval;
            let queued_frames = p.frames.len();
            if front.each == 0
                || should_skip_generated_for_backpressure(LAST_PRESENT_US.load(Acquire), queued_frames)
            {
                let done = p.frames.pop_front().unwrap();
                if done.each != 0 {
                    DROPPED.fetch_add(u64::from(done.each), Relaxed);
                }
                WAITING.notify_all();
                PACER_SHOWING.store(true, Release);
                drop(presenting);
                show_on_swap_presenter(host, &done.swap_chain, &done.pictures, done.window, Shown::Kept, Some(done.gen_value));
                PACER_SHOWING.store(false, Release);
                presenting = held(&PRESENTING);
                continue;
            }
            let swap_chain = front.swap_chain.clone();
            let pictures = front.pictures.clone();
            let window = front.window;
            let each = front.each;
            let shows = p.fit_to_refresh(interval, each);
            let mut schedule = build_frame_schedule(gpu_now, interval, each, shows);
            // Slot 0 goes out at once as before; a frame the refresh holds back may start later.
            let now_first = schedule.front().is_some_and(|&(_, s)| s == Shown::Generated(0));
            if now_first {
                schedule.pop_front();
            }
            if let Some(front_mut) = p.frames.front_mut() {
                front_mut.started = true;
                front_mut.waiting = schedule;
            }
            if !now_first {
                continue;
            }
            PACER_SHOWING.store(true, Release);
            drop(presenting);
            show_on_swap_presenter(host, &swap_chain, &pictures, window, Shown::Generated(0), Some(gen_value));
            PACER_SHOWING.store(false, Release);
            presenting = held(&PRESENTING);
            continue;
        }

        if front.waiting.is_empty() {
            p.frames.pop_front();
            WAITING.notify_all();
            continue;
        }
        if let Some(next) = p.frames.get(1) {
            // SAFETY: valid D3D12 fence.
            let gen_done = unsafe { p.gen_fence.GetCompletedValue() };
            if gen_done == u64::MAX {
                p.frames.clear();
                p.last_gpu_ready = None;
                WAITING.notify_all();
                continue;
            }
            if (p.frames.len() >= MAX_QUEUED_FRAMES || front.waiting.len() <= 1)
                && fence_reached(gen_done, next.gen_value)
            {
                if let Some(done) = p.frames.pop_front() {
                    let skipped = done.waiting.iter().filter(|(_, s)| matches!(s, Shown::Generated(_))).count() as u64;
                    if skipped != 0 {
                        DROPPED.fetch_add(skipped, Relaxed);
                    }
                    let needs_kept = done.waiting.iter().any(|(_, s)| *s == Shown::Kept);
                    WAITING.notify_all();
                    if needs_kept {
                        LATE.fetch_add(1, Relaxed);
                        PACER_SHOWING.store(true, Release);
                        drop(presenting);
                        show_on_swap_presenter(
                            host,
                            &done.swap_chain,
                            &done.pictures,
                            done.window,
                            Shown::Kept,
                            Some(done.gen_value),
                        );
                        PACER_SHOWING.store(false, Release);
                        presenting = held(&PRESENTING);
                    }
                }
                continue;
            }
        }
        let due = front.waiting.front().unwrap().0;
        let now = Instant::now();
        if due > now {
            drop(presenting);
            wait_until_or_wake(due);
            presenting = held(&PRESENTING);
            continue;
        }
        let swap_chain = front.swap_chain.clone();
        let pictures = front.pictures.clone();
        let window = front.window;
        let gen_value = front.gen_value;
        let due_pick = p.frames.front_mut().and_then(|f| take_due(&mut f.waiting, now));
        if let Some((shown, skipped)) = due_pick {
            if skipped != 0 {
                DROPPED.fetch_add(skipped, Relaxed);
            }
            if p.frames.front().is_some_and(|f| f.waiting.is_empty()) {
                p.frames.pop_front();
                WAITING.notify_all();
            }
            PACER_SHOWING.store(true, Release);
            drop(presenting);
            let _zone = mivc_tracy::zone!("frame generation: show a waiting picture");
            show_on_swap_presenter(host, &swap_chain, &pictures, window, shown, Some(gen_value));
            PACER_SHOWING.store(false, Release);
            presenting = held(&PRESENTING);
        }
    }
}

/// Reports diagnostics-build frame generation counters.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let seconds = held(&LAST).replace(Instant::now()).map_or(0.0, |last| last.elapsed().as_secs_f64());
    if generated_each() == 0 && TITLE_FRAMES.load(Relaxed) == 0 {
        return;
    }
    let take = |v: &AtomicU64| v.swap(0, Relaxed) as f64;
    let per_second = |v: f64| if seconds > 0.0 { v / seconds } else { 0.0 };
    let [dlss, fsr, mvfg, ditto] = Generator::ALL.map(|g| g.index());
    for (name, index) in [("MVFG", mvfg), ("DittoSR", ditto)] {
        tracing::debug!(
            "  frame generation by {name}: per second {:.1} frames generated; per frame of the title {:.2} failed; \
             since the start {} contexts made",
            per_second(take(&GENERATED[index])),
            take(&FAILED[index]) / frames,
            FEATURES[index].load(Relaxed),
        );
    }
    let (presented, title) = (take(&PRESENTED), take(&TITLE_FRAMES));
    tracing::debug!(
        "  frame generation {}: per second {:.1} frames generated by DLSS and {:.1} by FSR, {:.1} presented by \
         it, {:.1} of the title's frames; per frame of the title {:.2} input copies, {:.2} presented as they are \
         for no submitted dispatch, {:.2} for no camera, {:.2} read back at once, {:.2} failed with DLSS and \
         {:.2} with FSR (generation, feature or list), {:.2} resets, {:.2} of its own pictures shown late (the \
         next frame was there), {:.2} generated pictures let go; {} inputs of lists never submitted; since the \
         start {} DLSS features and {} FSR contexts made, {} input copy pairs",
        match (running(), generated_each()) {
            (Some(generator), n) if n != 0 => format!("{} {}x", generator.name(), n + 1),
            _ => "off".to_owned(),
        },
        per_second(take(&GENERATED[dlss])),
        per_second(take(&GENERATED[fsr])),
        per_second(presented),
        per_second(title),
        take(&COPIED) / frames,
        take(&NO_INPUTS) / frames,
        take(&NO_CAMERA) / frames,
        take(&STEPPED_ASIDE) / frames,
        take(&FAILED[dlss]) / frames,
        take(&FAILED[fsr]) / frames,
        take(&RESETS) / frames,
        take(&LATE) / frames,
        take(&DROPPED) / frames,
        UNSUBMITTED.swap(0, Relaxed),
        FEATURES[dlss].load(Relaxed),
        FEATURES[fsr].load(Relaxed),
        COPIES_MADE.load(Relaxed),
    );
}


/// Frame generation count asked per title frame for Streamline (`crate::slfg`).
pub(crate) fn asked_count() -> u32 {
    asked()
}

/// A frame's inputs for Streamline's frame generation: the copies of its
/// depth and motion vectors and what its constants are made of.
pub(crate) struct ForStreamline {
    pub depth: ID3D12Resource,
    pub vectors: ID3D12Resource,
    pub render: [u32; 2],
    pub vectors_size: [u32; 2],
    projection: StreamlineProjection,
    jitter: [f32; 2],
    vectors_scale: [f32; 2],
    reset: bool,
    depth_inverted: bool,
    vectors_jittered: bool,
    /// Held until a later present (the copies the tags name).
    pub keep: Box<dyn std::any::Any + Send>,
}

struct StreamlineProjection {
    to_clip: [[f32; 4]; 4],
    from_clip: [[f32; 4]; 4],
    near: f32,
    far: f32,
    fov: f32,
    aspect: f32,
}

impl StreamlineProjection {
    fn new(planes: [f32; 2], fov: f32, render: [u32; 2], depth_inverted: bool) -> Option<Self> {
        const FAR_LIMIT: f32 = 1e30;
        // The title can list the two planes in reverse order. Keep the
        // far-plane constant finite when the projection extends to infinity.
        let near = planes[0].min(planes[1]);
        let far = planes[0].max(planes[1]);
        if planes.iter().any(|plane| plane.is_nan())
            || !(0.0 < near && near < far.min(FAR_LIMIT) && 0.01 < fov && fov < 3.1)
            || render.contains(&0)
        {
            return None;
        }
        // Left-handed perspective in Streamline's row-vector layout.
        // Keep intermediate calculations in f64 for close or large planes.
        let aspect = f64::from(render[0]) / f64::from(render[1]);
        let y = 1.0 / (f64::from(fov) * 0.5).tan();
        let x = y / aspect;
        let (n, f) = (f64::from(near), f64::from(far));
        let (a, b) = match (far >= FAR_LIMIT, depth_inverted) {
            (false, false) => (f / (f - n), -n * f / (f - n)),
            (false, true) => (-n / (f - n), n * f / (f - n)),
            (true, false) => (1.0, -n),
            (true, true) => (0.0, n),
        };
        let to_clip = single(&[[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, a, 1.0], [0.0, 0.0, b, 0.0]]);
        let from_clip = single(&[[1.0 / x, 0.0, 0.0, 0.0], [0.0, 1.0 / y, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0 / b], [0.0, 0.0, 1.0, -a / b]]);
        if !to_clip.iter().chain(&from_clip).flatten().all(|v| v.is_finite()) {
            return None;
        }
        Some(Self { to_clip, from_clip, near, far: far.min(FAR_LIMIT), fov, aspect: aspect as f32 })
    }
}

#[cfg(test)]
#[test]
fn streamline_projection_maps_depth_and_inverts_clip_space() {
    let near = 0.2;
    for far in [900.0, f32::INFINITY, f32::MAX] {
        for inverted in [false, true] {
            let planes = if inverted { [far, near] } else { [near, far] };
            let projection = StreamlineProjection::new(planes, 1.0, [2560, 1080], inverted).unwrap();
            let m = projection.to_clip;
            let depth = |z: f32| m[2][2] + m[3][2] / z;
            let near_depth = if inverted { 1.0 } else { 0.0 };
            assert!((depth(near) - near_depth).abs() < 1e-6);
            assert!((depth(far) - (1.0 - near_depth)).abs() < 1e-6);
            assert!((m[1][1] / m[0][0] - 2560.0 / 1080.0).abs() < 1e-6);
            assert!(projection.far.is_finite());

            let to_double = |m: [[f32; 4]; 4]| m.map(|row| row.map(f64::from));
            let round_trip = mul(&to_double(m), &to_double(projection.from_clip));
            for (i, row) in round_trip.iter().enumerate() {
                for (j, value) in row.iter().enumerate() {
                    assert!((value - f64::from(i == j)).abs() < 1e-6);
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn streamline_projection_rejects_invalid_inputs() {
    for planes in [[f32::NAN, 20.0], [1.0, f32::NAN], [1.0, 1.0], [0.0, 20.0], [f32::INFINITY; 2]] {
        assert!(StreamlineProjection::new(planes, 1.0, [1280, 720], true).is_none());
    }
    assert!(StreamlineProjection::new([1.0, 20.0], f32::INFINITY, [1280, 720], true).is_none());
    assert!(StreamlineProjection::new([1.0, 20.0], 1.0, [0, 720], true).is_none());
}

/// The inputs of the frame last submitted, taken (each frame's once), for
/// Streamline's frame generation. Consume the frame even with generation off.
pub(crate) fn for_streamline(enabled: bool) -> Option<ForStreamline> {
    let inputs = take_submitted()?;
    if !enabled {
        return None;
    }
    for (size, (width, height, _)) in [inputs.render, inputs.vectors_size].into_iter().zip(inputs.copies.made_for) {
        if size.contains(&0) || u64::from(size[0]) > width || size[1] > height {
            return None;
        }
    }
    if !inputs.jitter.iter().chain(&inputs.vectors_scale).all(|v| v.is_finite()) {
        return None;
    }
    let Some(projection) = StreamlineProjection::new(inputs.planes, inputs.fov, inputs.render, inputs.depth_inverted) else {
        NO_CAMERA.fetch_add(1, Relaxed);
        return None;
    };
    TITLE_FRAMES.fetch_add(1, Relaxed);
    Some(ForStreamline {
        depth: inputs.copies.depth.clone(),
        vectors: inputs.copies.vectors.clone(),
        render: inputs.render,
        vectors_size: inputs.vectors_size,
        projection,
        jitter: inputs.jitter,
        vectors_scale: inputs.vectors_scale,
        reset: inputs.reset,
        depth_inverted: inputs.depth_inverted,
        vectors_jittered: inputs.vectors_jittered,
        keep: Box::new(inputs.copies.clone()),
    })
}

impl ForStreamline {
    /// Leave camera motion to the title's vectors. Using the
    /// title's clip-to-clip transforms here produced ghosting on object edges.
    pub(crate) fn constants(&self, reset_history: bool) -> crate::slfg::abi::Constants {
        use crate::slfg::abi;
        let scale = |v: f32| if v == 0.0 { 1.0 } else { v };
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        abi::Constants {
            base: abi::BaseStructure::new(abi::CONSTANTS, 2),
            camera_view_to_clip: self.projection.to_clip,
            clip_to_camera_view: self.projection.from_clip,
            clip_to_lens_clip: identity,
            clip_to_prev_clip: identity,
            prev_clip_to_clip: identity,
            jitter_offset: self.jitter,
            mvec_scale: [0, 1].map(|i| scale(self.vectors_scale[i]) / self.vectors_size[i] as f32),
            camera_pinhole_offset: [0.0, 0.0],
            camera_pos: [0.0, 0.0, 0.0],
            camera_up: [0.0, 1.0, 0.0],
            camera_right: [1.0, 0.0, 0.0],
            camera_fwd: [0.0, 0.0, 1.0],
            camera_near: self.projection.near,
            camera_far: self.projection.far,
            camera_fov: self.projection.fov,
            camera_aspect_ratio: self.projection.aspect,
            motion_vectors_invalid_value: 0.0,
            depth_inverted: abi::boolean(self.depth_inverted),
            camera_motion_included: abi::TRUE,
            motion_vectors_3d: abi::FALSE,
            reset: abi::boolean(self.reset || reset_history),
            orthographic_projection: abi::FALSE,
            motion_vectors_dilated: abi::FALSE,
            motion_vectors_jittered: abi::boolean(self.vectors_jittered),
            min_relative_linear_depth_object_separation: 40.0,
        }
    }
}

#[cfg(test)]
mod pacing_tests {
    use super::{
        BACKPRESSURE_STALL_US, Duration, Instant, Shown, VecDeque, anchor_wait_cap, build_frame_schedule, clamp_step,
        fence_reached, picked_slots, refresh_share, should_skip_generated_for_backpressure_with, smooth_gpu_interval,
    };

    #[test]
    fn fence_reached_rejects_device_removed_sentinel() {
        assert!(fence_reached(0, 0));
        assert!(fence_reached(5, 5));
        assert!(fence_reached(6, 5));
        assert!(!fence_reached(4, 5));
        assert!(!fence_reached(u64::MAX, 5));
        assert!(!fence_reached(u64::MAX, 0));
    }

    #[test]
    fn gpu_interval_ema_and_even_frame_schedule() {
        let t0 = Instant::now();
        assert_eq!(smooth_gpu_interval(Duration::from_millis(33), None, t0), Duration::from_millis(33));
        let mut interval = Duration::from_millis(33);
        let mut last = t0;
        for _ in 0..20 {
            let now = last + Duration::from_millis(20);
            interval = smooth_gpu_interval(interval, Some(last), now);
            last = now;
        }
        assert!(
            interval >= Duration::from_millis(19) && interval <= Duration::from_millis(21),
            "expected ~20 ms after convergence, got {interval:?}"
        );
        let sched_2x = build_frame_schedule(t0, Duration::from_millis(20), 1, 2);
        assert_eq!(sched_2x.len(), 2);
        assert!(sched_2x[0] == (t0, Shown::Generated(0)));
        assert!(sched_2x[1].1 == Shown::Kept);
        assert_eq!(sched_2x[1].0.duration_since(t0), Duration::from_millis(10));
        let sched_4x = build_frame_schedule(t0, Duration::from_millis(40), 3, 4);
        assert_eq!(sched_4x.len(), 4);
        assert!(sched_4x[0] == (t0, Shown::Generated(0)));
        assert!(sched_4x[1].1 == Shown::Generated(1));
        assert_eq!(sched_4x[1].0.duration_since(t0), Duration::from_millis(10));
        assert!(sched_4x[2].1 == Shown::Generated(2));
        assert_eq!(sched_4x[2].0.duration_since(t0), Duration::from_millis(20));
        assert!(sched_4x[3].1 == Shown::Kept);
        assert_eq!(sched_4x[3].0.duration_since(t0), Duration::from_millis(30));
    }

    #[test]
    fn clamp_step_bounds_low_fps_and_spikes() {
        assert_eq!(clamp_step(Duration::from_millis(1)), Duration::from_millis(4));
        assert_eq!(clamp_step(Duration::from_micros(33_333)), Duration::from_micros(33_333));
        assert_eq!(clamp_step(Duration::from_micros(66_667)), Duration::from_micros(66_667));
        assert_eq!(clamp_step(Duration::from_millis(120)), Duration::from_millis(120));
        assert_eq!(clamp_step(Duration::from_millis(250)), Duration::from_millis(160));
    }

    #[test]
    fn anchor_wait_cap_keeps_kept_before_next_present() {
        // 15 FPS (~66.7 ms), 30 FPS (~33.3 ms), 60 FPS (~16.7 ms), and clamped 160 ms.
        for interval in [
            Duration::from_micros(16_667),
            Duration::from_micros(33_333),
            Duration::from_micros(66_667),
            Duration::from_millis(160),
        ] {
            for each in 1..=3 {
                let step = interval / (each + 1);
                let cap = anchor_wait_cap(interval, each);
                let kept_at = step * each + cap;
                assert!(
                    kept_at < interval,
                    "each={each} interval={interval:?}: kept_at={kept_at:?} must stay < interval"
                );
                assert!(cap > Duration::ZERO, "each={each} interval={interval:?}: cap must be positive");
            }
        }
        // Verify concrete 2x caps at 15 FPS and 30 FPS (slot - 1 ms margin).
        assert_eq!(anchor_wait_cap(Duration::from_millis(66), 1), Duration::from_millis(32));
        assert_eq!(anchor_wait_cap(Duration::from_millis(34), 1), Duration::from_millis(16));
        // At 4x (each=3), cap stays below 1/4 interval so 4x never overflows the next present.
        assert_eq!(anchor_wait_cap(Duration::from_millis(64), 3), Duration::from_millis(15));
    }

    #[test]
    fn smooth_gpu_interval_damps_single_frame_upward_spike() {
        let t0 = Instant::now();
        let smoothed = smooth_gpu_interval(Duration::from_millis(33), Some(t0), t0 + Duration::from_millis(160));
        assert!(
            smoothed <= Duration::from_millis(36),
            "single 160 ms spike must not inflate pacing interval excessively, got {smoothed:?}"
        );
    }

    #[test]
    fn backpressure_helper_ignores_normal_vblank_and_flags_saturation() {
        // Normal non-tearing vblank waits (240/144/120/60 Hz) even at 2 pipelined frames stay full-rate FG.
        for us in [4_200, 6_950, 8_350, 17_500] {
            assert!(!should_skip_generated_for_backpressure_with(false, us, 1));
            assert!(!should_skip_generated_for_backpressure_with(false, us, 2));
        }
        // Only >=3 queued frames with >=22 ms Present or >=34 ms multi-vblank stall skips; tearing stays off.
        assert!(should_skip_generated_for_backpressure_with(false, 22_000, 3));
        assert!(should_skip_generated_for_backpressure_with(false, BACKPRESSURE_STALL_US, 1));
        assert!(!should_skip_generated_for_backpressure_with(true, BACKPRESSURE_STALL_US, 3));
    }

    #[test]
    fn refresh_cap_spreads_shown_pictures_and_always_keeps_the_title_frame() {
        let t0 = Instant::now();
        let at = |q: &VecDeque<(Instant, Shown)>| q.iter().map(|&(t, sh)| (t.duration_since(t0).as_millis(), sh)).collect::<Vec<_>>();
        assert!(at(&build_frame_schedule(t0, Duration::from_millis(40), 3, 2)) == [(10, Shown::Generated(1)), (30, Shown::Kept)]);
        assert!(at(&build_frame_schedule(t0, Duration::from_millis(40), 3, 1)) == [(30, Shown::Kept)]);
        assert!(picked_slots(2, 2).eq([1, 2]));
        assert!(picked_slots(7, 4).eq([1, 3, 5, 7]));
        assert!(picked_slots(3, 9).eq([0, 1, 2, 3]));
    }

    #[test]
    fn refresh_share_holds_the_shown_rate_to_the_display() {
        let run = |fit: f64, all: u32, frames: usize| {
            let mut credit = 0.0;
            (0..frames).map(|_| refresh_share(&mut credit, fit, all)).collect::<Vec<u32>>()
        };
        // A 30 fps title on 60 Hz, timing noise either way: 2 every frame at 2x, 3x and 4x.
        for fit in [2.0, 1.99, 2.01, 1.95] {
            for all in [2, 3, 4] {
                assert!(run(fit, all, 120).iter().all(|&n| n == 2), "fit {fit} all {all}");
            }
        }
        assert!(run(4.8, 4, 60).iter().all(|&n| n == 4));
        assert_eq!(run(1.5, 4, 100).iter().sum::<u32>(), 150);
        assert!(run(0.4, 4, 10).iter().all(|&n| n == 1));
    }
}
