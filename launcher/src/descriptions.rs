use crate::config::{
    DisplayMode, FRAME_LOCK_VSYNC, FRAME_LOCK_MAX_CAP, FrameGenChoice, HardwarePreset,
    LauncherConfig, UpscaleQuality, UpscalerChoice, VendorCacheMode, frame_lock_label,
};
use crate::gpu::HardwareInfo;

// --- Setting Documentation Record ---
/// Holds contextual documentation synced dynamically to a setting's current value.
pub struct SettingDoc {
    pub title: String,
    pub summary: String,
    pub value_name: String,
    pub value_detail: String,
    pub warning: Option<String>,
    pub preview_kind: &'static str,
}

// --- Value-Aware Lookup ---
/// Returns a value-specific title, summary, and live detail string for a settings key.
pub fn describe_setting(
    key: &str,
    cfg: &LauncherConfig,
    hw: &HardwareInfo,
    sl_ok: bool,
    fsr_ok: bool,
) -> SettingDoc {
    match key {
        "preset" => SettingDoc {
            title: "Graphics Preset".into(),
            summary: "A starting set of picture and world settings: a console's (Xbox Series X or S) or PC low to ultra.".into(),
            value_name: cfg.preset.label().into(),
            value_detail: match cfg.preset {
                HardwarePreset::XboxSeriesX => "Full-detail Xbox Series X graphics profile (1080p Quality upscaling, dense crowds, and high shadows/reflections).".into(),
                HardwarePreset::XboxSeriesS => "Lighter Xbox Series S profile (720p Balanced, reduced vegetation/crowds) for lower VRAM and steady 30 FPS.".into(),
                HardwarePreset::LowMaxFps => "Stripped CPU/GPU profile (720p Performance, draw-call reduction ON) maximizing raw frame rate on older hardware.".into(),
                HardwarePreset::Medium => "1080p Balanced upscaling, medium shadows and reflections, reduced crowds, textures capped at 2048. Runs the title as Series X.".into(),
                HardwarePreset::High => "1080p Quality upscaling, high shadows and reflections, near-full crowds and 16x filtering. Runs the title as Series X.".into(),
                HardwarePreset::Ultra => "Up to 1440p Quality upscaling, high water, longer detail distance, full crowds; ray tracing on 12 GB cards and up.".into(),
                HardwarePreset::Custom => "Modified manually beyond stock console presets; individual toggles and sliders override console defaults.".into(),
            },
            warning: None,
            preview_kind: "preset",
        },
        "custom_sku" => SettingDoc {
            title: "Console Profile".into(),
            summary: "Which console the game runs as: Series X (more detail) or Series S (lighter on the graphics card).".into(),
            value_name: if cfg.custom_console_series_x { "Xbox Series X" } else { "Xbox Series S" }.into(),
            value_detail: if cfg.custom_console_series_x {
                "Boots with higher Series X render target precision and shader feature flags.".into()
            } else {
                "Boots with lighter Series S render targets and reduced memory footprint.".into()
            },
            warning: None,
            preview_kind: "preset",
        },
        "display_mode" => SettingDoc {
            title: "Display Mode".into(),
            summary: "Full screen without borders, or a window you can resize.".into(),
            value_name: match cfg.display_mode {
                DisplayMode::Borderless => "Borderless Fullscreen".into(),
                DisplayMode::Windowed => "Windowed".into(),
            },
            value_detail: match cfg.display_mode {
                DisplayMode::Borderless => "Covers the active monitor edge-to-edge with fast Alt+Tab switching and DXGI tearing support.".into(),
                DisplayMode::Windowed => "Runs inside a movable desktop window at your chosen output resolution.".into(),
            },
            warning: None,
            preview_kind: "display",
        },
        "resolution" => SettingDoc {
            title: "Display Resolution".into(),
            summary: "The size of the picture the game shows, from the sizes your screen supports.".into(),
            value_name: cfg.resolution.label(),
            value_detail: if cfg.resolution.width <= 1280 {
                "Low pixel count minimizes GPU shader load and improves frame pacing on mid-range GPUs.".into()
            } else if cfg.resolution.width <= 1920 {
                "Sharp 1080p standard output balancing visual detail with fast frame generation overhead.".into()
            } else {
                "High-DPI output resolution for maximum sharpness when paired with DLSS/FSR upscaling.".into()
            },
            warning: None,
            preview_kind: "display",
        },
        "frame_lock" => SettingDoc {
            title: "Frame Lock".into(),
            summary: "Locks the frame rate to the screen (V-Sync) or caps it at a number you pick.".into(),
            value_name: frame_lock_label(cfg.frame_lock),
            value_detail: if cfg.frame_lock == FRAME_LOCK_VSYNC {
                "Synchronizes presentation to monitor refresh rate. Locks Frame Generation while active.".into()
            } else if cfg.frame_lock > FRAME_LOCK_MAX_CAP {
                "Unlocks the DXGI swapchain for maximum throughput and unthrottled Frame Generation.".into()
            } else {
                format!("Caps presentation at {} FPS for steadier frame pacing.", cfg.frame_lock)
            },
            warning: if cfg.frame_lock == FRAME_LOCK_VSYNC && cfg.frame_gen != FrameGenChoice::Off {
                Some("* V-Sync is ON — disable V-Sync or choose a numeric cap / Unlimited to use Frame Generation.".into())
            } else {
                None
            },
            preview_kind: "display",
        },
        "allow_tearing" => SettingDoc {
            title: "Immediate Present (Allow Tearing)".into(),
            summary: "With V-Sync off, each frame is shown the moment it is ready: less input delay, but lines may tear across the screen.".into(),
            value_name: if cfg.allow_tearing { "On" } else { "Off" }.into(),
            value_detail: if cfg.allow_tearing {
                "Minimizes input lag and prevents DWM compositor stalls when frame pacing varies.".into()
            } else {
                "Uses standard queued flip-model presentation to avoid visible horizontal tearing lines.".into()
            },
            warning: None,
            preview_kind: "display",
        },
        "upscaler" => SettingDoc {
            title: "Super Resolution Upscaler".into(),
            summary: "Draws the game smaller and scales it up to your resolution: more frames per second at a similar sharpness.".into(),
            value_name: cfg.upscaler.label().into(),
            value_detail: match cfg.upscaler {
                UpscalerChoice::Auto => "Automatically picks NVIDIA DLSS on RTX hardware or AMD FSR 3 on other GPUs when SDK DLLs are installed.".into(),
                UpscalerChoice::NvidiaDlss => "Uses NVIDIA DLSS Super Resolution via Streamline for temporal anti-aliasing and sharpness.".into(),
                UpscalerChoice::AmdFsr => "Uses AMD FidelityFX Super Resolution 3 across NVIDIA, AMD, and Intel GPUs.".into(),
                UpscalerChoice::IntelXess => "Uses Intel XeSS Super Resolution on NVIDIA, AMD and Intel cards (libxess.dll from the Intel XeSS SDK). Frame generation works with it.".into(),
                UpscalerChoice::Native => "Disables upscaling and renders at 100% Title Native scale, locking the Quality selector.".into(),
            },
            warning: match cfg.upscaler {
                UpscalerChoice::NvidiaDlss if !sl_ok => Some("* NVIDIA Streamline SDK DLLs not found yet (see Performance > Upscaler SDKs).".into()),
                UpscalerChoice::AmdFsr if !fsr_ok => Some("* AMD FidelityFX FSR DLLs not found yet (see Performance > Upscaler SDKs).".into()),
                UpscalerChoice::IntelXess if !crate::xess::upscaler_installed(&cfg.runtime_dir) => {
                    Some("* Intel XeSS upscaler not found yet: Performance > Upscaler SDKs > Fetch Intel XeSS SDK (the game uses its own upscaler until then).".into())
                }
                _ => None,
            },
            preview_kind: "display",
        },
        "upscale_quality" => SettingDoc {
            title: "Upscaler Quality Preset".into(),
            summary: "How small the game draws before the upscaler scales it up: lower is faster, higher is sharper.".into(),
            value_name: cfg.upscale_quality.label().into(),
            value_detail: if cfg.upscaler == UpscalerChoice::Native {
                "Locked to 100% because Title Native upscaling is active.".into()
            } else {
                match cfg.upscale_quality {
                    UpscaleQuality::Quality => "Renders internally at 67% resolution — highest image fidelity with solid speedups.".into(),
                    UpscaleQuality::Balanced => "Renders at 58% resolution — ideal sweet spot between texture stability and frame rate.".into(),
                    UpscaleQuality::Performance => "Renders at 50% resolution — maximum GPU savings for 1440p/4K or entry cards.".into(),
                    UpscaleQuality::DlaaNative => "Runs full 100% resolution with DLSS/FSR temporal anti-aliasing instead of downscaling.".into(),
                }
            },
            warning: None,
            preview_kind: "display",
        },
        "sharpening" => SettingDoc {
            title: "Upscaler Sharpening".into(),
            summary: "How much the upscaled picture is sharpened.".into(),
            value_name: format!("{:.2}", cfg.sharpening),
            value_detail: if cfg.sharpening < 0.2 {
                "Minimal sharpening preserves soft filmic edges without ringing artifacts.".into()
            } else if cfg.sharpening <= 0.55 {
                "Balanced crispness recovering fine textures lost during temporal reconstruction.".into()
            } else {
                "Strong edge accentuation; watch for over-sharpened foliage or shimmering fences.".into()
            },
            warning: None,
            preview_kind: "display",
        },
        "frame_gen" | "fg_mult" | "hudless_fg" => {
            let fg = cfg.resolve_frame_gen(hw, sl_ok, fsr_ok);
            let active_name = if fg.active {
                format!("{} ({}x)", fg.engine_name, fg.effective_mult)
            } else {
                cfg.frame_gen.label().into()
            };
            SettingDoc {
                title: if key == "fg_mult" {
                    "Frame Generation Multiplier"
                } else if key == "hudless_fg" {
                    "HUD-less Frame Preservation"
                } else {
                    "Frame Generation Engine"
                }
                .into(),
                summary: "Adds generated frames between the game's own, so motion looks smoother. Needs V-Sync off; adds a little input delay.".into(),
                value_name: active_name,
                value_detail: if key == "hudless_fg" {
                    if cfg.hudless_fg {
                        "Separates HUD and minimap overlays so generated frames never ghost text or GPS icons.".into()
                    } else {
                        "Blends generated frames across the full backbuffer, which may shimmer static HUD elements.".into()
                    }
                } else if !fg.active {
                    "Frame Generation is currently inactive or locked by an incompatible setting.".into()
                } else if fg.engine_arg == "xess" {
                    format!(
                        "Intel XeSS frame generation at {}x (up to 4x, within what the card offers). Intel's swap chain makes and paces the extra frames on NVIDIA, AMD and Intel cards; it needs the DLSS or FSR upscaler on.",
                        fg.effective_mult
                    )
                } else {
                    format!(
                        "Active engine: {} at {}x output multiplier (max {}x on current backend).",
                        fg.engine_name, fg.effective_mult, fg.max_mult
                    )
                },
                warning: if fg.conflict_warning.is_some() {
                    fg.conflict_warning
                } else if fg.active && hw.vram_mb <= 7_000 && fg.effective_mult > 2 {
                    Some("6 GB VRAM warning: 3x/4x Frame Gen adds ~620+ MB VRAM and can trigger a 5-FPS WDDM spill; use 2x or Off.".into())
                } else {
                    None
                },
                preview_kind: "fg",
            }
        }
        "shadow_quality" => {
            let names = ["Low", "Medium", "High", "Ultra"];
            let idx = (cfg.shadow_quality as usize).min(3);
            SettingDoc {
                title: "Shadow Quality".into(),
                summary: "How sharp shadows are and how far away they are drawn.".into(),
                value_name: names[idx].into(),
                value_detail: match idx {
                    0 => "Disables screen-space and long shadows for minimal pixel shader cost.".into(),
                    1 => "Half-resolution cascades with short draw range for budget GPUs.".into(),
                    2 => "Full directional and long shadows matching Xbox Series console clarity.".into(),
                    _ => "Full cascade resolution plus particle and high-detail decoration shadows.".into(),
                },
                warning: None,
                preview_kind: "none",
            }
        }
        "reflection_quality" => {
            let names = ["Low", "Medium", "High", "Ultra"];
            let idx = (cfg.reflection_quality as usize).min(3);
            SettingDoc {
                title: "Reflection Quality".into(),
                summary: "Quality of reflections on car paint, windows and wet roads.".into(),
                value_name: names[idx].into(),
                value_detail: match idx {
                    0 => "Minimal cubemap fallback with zero extra SSRO samples.".into(),
                    1 => "1x SSRO sample pass with basic specular reflections on nearby cars and glass.".into(),
                    2 => "2x SSRO samples balancing sharp metallic car reflections with moderate GPU cost.".into(),
                    _ => "4x SSRO sample count for clean car body, window, and wet surface reflections.".into(),
                },
                warning: None,
                preview_kind: "none",
            }
        }
        "water_quality" => SettingDoc {
            title: "Water Reflections".into(),
            summary: "Sharper reflections on the sea, pools and puddles.".into(),
            value_name: if cfg.water_quality > 0 { "High (SSR)" } else { "Normal" }.into(),
            value_detail: if cfg.water_quality > 0 {
                "Enables 512x256 SSR water reflections for shoreline palm and skyline mirror highlights.".into()
            } else {
                "Uses lightweight low-res environment reflections on water surfaces.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "ray_tracing" => SettingDoc {
            title: "Ray-Traced Lighting & Shadows".into(),
            summary: "Ray-traced light and shadows: more natural lighting at a large cost in frame rate. Needs a card with ray tracing.".into(),
            value_name: if cfg.ray_tracing { "On" } else { "Off" }.into(),
            value_detail: if !hw.dxr_supported || hw.is_8gb_tier() || hw.vram_mb < 9_500 {
                "Locked off because GPU DXR support and >8 GB VRAM / >8 GB RAM headroom are required.".into()
            } else if cfg.ray_tracing {
                "Traces dynamic hardware RT shadows and bounced illumination at noticeably higher CPU/VRAM cost.".into()
            } else {
                "Uses fast rasterized lighting and shadow maps for higher raw frame rate.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "shader_replace" => SettingDoc {
            title: "Enhanced Surface & Reflection Shaders".into(),
            summary: "MiamiVice's fixes to how wet surfaces, wood, glass and shadows look.".into(),
            value_name: if cfg.shader_replace_enabled { "On" } else { "Off" }.into(),
            value_detail: if cfg.shader_replace_enabled {
                "Fixes overly plastic wet wood planks and enhances metallic and glass specular depth.".into()
            } else {
                "Runs unmodified original console shaders without wet-surface or contrast tuning.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "ambient_light" => SettingDoc {
            title: "Soft Ambient Indirect Lighting".into(),
            summary: "Adds soft light from the sky to shaded places, so they are not too dark.".into(),
            value_name: if cfg.ambient_light { "On" } else { "Off" }.into(),
            value_detail: if cfg.ambient_light {
                "Preserves atmospheric fill in shaded alleys and indoor interiors.".into()
            } else {
                "Uses raw base lighting values with darker unlit shadow areas.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "ambient_specular" => SettingDoc {
            title: "Surface Reflection Specular Polish".into(),
            summary: "Shine on metal and wet surfaces from the light around them.".into(),
            value_name: if cfg.ambient_specular { "On" } else { "Off" }.into(),
            value_detail: if cfg.ambient_specular {
                "Enhances vehicle paint clearcoat and architectural glass highlights.".into()
            } else {
                "Disables ambient specular lift for a flatter matte look.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "motion_blur" => SettingDoc {
            title: "Motion Blur".into(),
            summary: "Blurs high-speed vehicle movement and quick camera pans.".into(),
            value_name: if cfg.motion_blur { "On" } else { "Off" }.into(),
            value_detail: if cfg.motion_blur {
                "Adds cinematic speed blur during fast driving and turns.".into()
            } else {
                "Keeps all motion frames razor sharp — preferred when using Frame Generation.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "population_density" => SettingDoc {
            title: "Population Density (CPU-Bound)".into(),
            summary: "How many people walk the streets and beaches. Fewer is easier on the CPU.".into(),
            value_name: format!("{:.2}x", cfg.population_density),
            value_detail: if cfg.population_density <= 0.55 {
                "Quiet street crowds saving substantial main-thread AI and draw-call CPU time.".into()
            } else if cfg.population_density <= 0.90 {
                "Moderate city crowds balancing authentic atmosphere with lower CPU spikes.".into()
            } else {
                "Full console-density crowds; demands strong single-thread CPU performance.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "vehicle_density" => SettingDoc {
            title: "Vehicle Traffic Density (CPU-Bound)".into(),
            summary: "How many cars drive around. Fewer is easier on the CPU.".into(),
            value_name: format!("{:.2}x", cfg.vehicle_density),
            value_detail: if cfg.vehicle_density <= 0.55 {
                "Light highway traffic reducing physics and draw-call overhead during driving.".into()
            } else if cfg.vehicle_density <= 0.90 {
                "Balanced urban traffic flow for mid-range 6-core processors.".into()
            } else {
                "Peak console traffic density across highways and downtown intersections.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "draw_scale" => SettingDoc {
            title: "World Draw Scale".into(),
            summary: "Direct draw-call / render range budget scaling across buildings, props, and street details.".into(),
            value_name: format!("{:.2}x", cfg.draw_scale),
            value_detail: if cfg.draw_scale <= 0.70 {
                "RDR2/Cyberpunk mid-range optimization: trims distant CPU draw-call submission overhead for higher minimum FPS.".into()
            } else {
                "Preserves full console draw distance across the Vice City skyline and beaches.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "crowd_density" => SettingDoc {
            title: "Crowd Density (HLE Population Hook)".into(),
            summary: "Multiplier applied by MiamiVice's runtime population hook to ambient sidewalk and beach pedestrians.".into(),
            value_name: format!("{:.2}x", cfg.crowd_density),
            value_detail: if cfg.crowd_density <= 0.65 {
                "Cuts pedestrian AI, pathing, and skinned mesh draw calls cleanly on 6-core CPUs.".into()
            } else {
                "High pedestrian density for busy boardwalks and clubs.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "traffic_density" => SettingDoc {
            title: "Traffic Density (HLE Vehicle Hook)".into(),
            summary: "Multiplier applied by MiamiVice's runtime population hook to ambient street and highway vehicles.".into(),
            value_name: format!("{:.2}x", cfg.traffic_density),
            value_detail: if cfg.traffic_density <= 0.65 {
                "Reduces vehicle physics ticks and unique chassis/texture uploads while driving on HDDs.".into()
            } else {
                "Full rush-hour traffic streams along downtown avenues and bridges.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "lod_scale" => SettingDoc {
            title: "World LOD Scale".into(),
            summary: "How far away buildings and objects keep their full detail.".into(),
            value_name: format!("{:.2}x", cfg.lod_scale),
            value_detail: if cfg.lod_scale < 0.7 {
                "Aggressive distance simplification drastically lowering geometry draw calls.".into()
            } else {
                "Maintains detailed far-horizon skyline meshes and road props.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "grass_lod" => SettingDoc {
            title: "Grass & Foliage Density".into(),
            summary: "How far away grass, palm leaves and plants are drawn.".into(),
            value_name: format!("{:.2}", cfg.grass_lod),
            value_detail: if cfg.grass_lod < 0.35 {
                "Sparse grass tufts maximizing outdoor rural frame rate.".into()
            } else {
                "Lush coastal vegetation with heavier geometry fill rate cost.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "small_cull" => SettingDoc {
            title: "Small Object Culling".into(),
            summary: "Small far-away objects under this size are not drawn, which saves CPU time.".into(),
            value_name: format!("{:.2}", cfg.small_cull_threshold),
            value_detail: if cfg.small_cull_threshold >= 2.5 {
                "Aggressively culls tiny distant props, freeing significant CPU command-list work.".into()
            } else {
                "Preserves small roadside debris, signs, and fixtures at longer distances.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "cpu_draw_boost" => SettingDoc {
            title: "CPU Draw-Call Reduction".into(),
            summary: "Cuts work the CPU does each frame, for CPUs that hold the frame rate back.".into(),
            value_name: if cfg.cpu_draw_boost { "On" } else { "Off" }.into(),
            value_detail: if cfg.cpu_draw_boost {
                "Lowers command-list submission pressure and improves minimum FPS on 6-core CPUs.".into()
            } else {
                "Keeps full async compute and maximum vehicle mesh fidelity.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "texture_max_dim" => SettingDoc {
            title: "Texture Detail Cap".into(),
            summary: "The largest texture size kept on the graphics card, so textures fit in its memory.".into(),
            value_name: match cfg.texture_max_dim {
                0 => "Native (Full)",
                4096 => "Ultra (4096 px)",
                2048 => "High (2048 px)",
                _ => "Medium (1024 px)",
            }.into(),
            value_detail: match cfg.texture_max_dim {
                0 => "Loads full uncompressed console mip chains — best on 12 GB+ VRAM GPUs.".into(),
                4096 => "4K surface cap preventing occasional outlier VRAM spikes.".into(),
                2048 => "High 2K cap ideal for 8-10 GB GPUs, preserving sharpness with safe VRAM headroom.".into(),
                _ => "1K cap eliminating VRAM thrashing on entry GPUs or 8 GB configurations.".into(),
            },
            warning: None,
            preview_kind: "none",
        },
        "anisotropic" => SettingDoc {
            title: "Anisotropic Filtering".into(),
            summary: "Keeps roads and pavements sharp when seen at a low angle.".into(),
            value_name: if cfg.anisotropic <= 1 { "Off".into() } else { format!("{}x", cfg.anisotropic) },
            value_detail: format!(
                "{} sampling clarity along distant highways with virtually zero modern GPU cost.",
                if cfg.anisotropic >= 16 { "Maximum 16x" } else { "Balanced" }
            ),
            warning: None,
            preview_kind: "none",
        },
        "mip_lod_bias" => SettingDoc {
            title: "Texture Mip LOD Bias".into(),
            summary: "Makes textures sharper (lower) or softer (higher). Too sharp can shimmer.".into(),
            value_name: if (cfg.mip_lod_bias + 1.5).abs() < 0.05 {
                "Native (-1.5)".into()
            } else {
                format!("{:+.1}", cfg.mip_lod_bias)
            },
            value_detail: if (cfg.mip_lod_bias + 1.5).abs() < 0.05 {
                "Native -1.5 keeps textures sharp at all distances under DLSS/FSR.".into()
            } else if cfg.mip_lod_bias < -1.5 {
                format!("{:+.1} sharpens mips further at higher shimmer/bandwidth cost.", cfg.mip_lod_bias)
            } else if cfg.mip_lod_bias < -0.05 {
                format!("{:+.1} mildly softens fine detail while reducing aliasing.", cfg.mip_lod_bias)
            } else {
                format!("{:+.1} shifts mips coarser and makes textures look soft/painterly.", cfg.mip_lod_bias)
            },
            warning: if cfg.mip_lod_bias >= -0.05 {
                Some("0.0+ is 1.5+ mip levels blurrier than native (-1.5) and causes soft textures.".into())
            } else {
                None
            },
            preview_kind: "none",
        },
        "amd_antilag2" => SettingDoc {
            title: "AMD Anti-Lag 2".into(),
            summary: "Less delay between your input and the screen. AMD Radeon cards only; shown only on an AMD card.".into(),
            value_name: if cfg.amd_antilag2 { "On" } else { "Off" }.into(),
            value_detail: if cfg.amd_antilag2 {
                "The driver holds each frame's start back so input is read as late as possible.".into()
            } else {
                "Off; standard frame timing.".into()
            },
            warning: None,
            preview_kind: "fg",
        },
        "amd_fsr_fg_proxy" => SettingDoc {
            title: "FSR Frame Generation via AMD Swap Chain".into(),
            summary: "FSR frame generation runs through AMD's own swap chain, which generates and paces the frames. AMD Radeon cards only.".into(),
            value_name: if cfg.amd_fsr_fg_proxy { "On" } else { "Off" }.into(),
            value_detail: if cfg.amd_fsr_fg_proxy {
                "AMD's swap chain paces the generated frames (FSR 3.1 by default). Needs FSR frame generation on.".into()
            } else {
                "Off; MiamiVice shows and paces the generated frames itself.".into()
            },
            warning: None,
            preview_kind: "fg",
        },
        "reflex" => SettingDoc {
            title: "NVIDIA Reflex Low Latency".into(),
            summary: "NVIDIA Reflex: less delay between your input and the screen. NVIDIA cards only.".into(),
            value_name: cfg.reflex_mode.to_ascii_uppercase(),
            value_detail: match cfg.reflex_mode.as_str() {
                "boost" => "On + Boost holds higher GPU clocks alongside frame pacing sync for lowest latency.".into(),
                "on" => "Synchronizes CPU submission right before GPU scanout without forcing peak clocks.".into(),
                _ => "Disabled; standard host synchronization timing is used.".into(),
            },
            warning: None,
            preview_kind: "fg",
        },
        "dlss_rr" => SettingDoc {
            title: "DLSS Ray Reconstruction".into(),
            summary: "Replaces hand-tuned denoisers with an AI network for sharper ray-traced reflections and global illumination (nvngx_dlssd.dll).".into(),
            value_name: if cfg.dlss_ray_reconstruction { "On" } else { "Off" }.into(),
            value_detail: "Best used with Ray Tracing enabled on GeForce RTX cards when NVIDIA DLSS Ray Reconstruction SDK is installed.".into(),
            warning: None,
            preview_kind: "fg",
        },
        "reflex_frame_warp" => SettingDoc {
            title: "NVIDIA Reflex 2 Frame Warp".into(),
            summary: "Reprojects camera view just before scanout using the latest mouse/stick sample to cut camera latency (nvngx_latewarp.dll).".into(),
            value_name: cfg.reflex_frame_warp.label().into(),
            value_detail: match cfg.reflex_frame_warp {
                crate::config::TriState::Auto => "Auto enables Frame Warp automatically on NVIDIA GPUs when nvngx_latewarp.dll is installed.",
                crate::config::TriState::On => "Forces Reflex 2 Frame Warp enabled when the runtime SDK is present.",
                crate::config::TriState::Off => "Disabled; standard Reflex synchronization only.",
            }.into(),
            warning: None,
            preview_kind: "fg",
        },
        "frame_warp_reach" => SettingDoc {
            title: "Frame Warp Reach".into(),
            summary: "Maximum camera rotation angle in degrees that Reflex 2 Frame Warp may reproject per frame.".into(),
            value_name: if cfg.frame_warp_reach == 0 { "Auto (25 deg)".into() } else { format!("{} deg", cfg.frame_warp_reach) },
            value_detail: "Auto uses 25 deg. Larger angles reduce latency during rapid flicks; smaller angles limit disocclusion artifacts at screen edges.".into(),
            warning: None,
            preview_kind: "fg",
        },
        "dlss_neural_rendering" => SettingDoc {
            title: "DLSS 5 Neural Rendering".into(),
            summary: "Experimental neural shading pass using nvngx_dlssnr.dll (RTX 50 signed, or RTX 20/30/40 openNR compat).".into(),
            value_name: if cfg.dlss_neural_rendering { "On" } else { "Off" }.into(),
            value_detail: "Requires installing DLSS 5 Neural Rendering in Performance > Upscaler SDKs.".into(),
            warning: None,
            preview_kind: "fg",
        },
        "dlss_neural_rendering_scale" => SettingDoc {
            title: "Neural Rendering Resolution".into(),
            summary: "Fraction of output resolution fed into the DLSS 5 Neural Rendering pass.".into(),
            value_name: format!("{}%", cfg.dlss_neural_rendering_scale),
            value_detail: "100% prioritizes fidelity; 75% / 50% / 25% cut neural shader cost on mid-range GPUs.".into(),
            warning: None,
            preview_kind: "fg",
        },
        "postfx_depth_of_field" => SettingDoc {
            title: "Depth of Field".into(),
            summary: "Camera lens focus blur during aiming, cutscenes, and background vistas.".into(),
            value_name: cfg.postfx_depth_of_field.label().into(),
            value_detail: "Auto follows the game; Off removes background bokeh blur for sharper clarity and a small FPS boost.".into(),
            warning: None,
            preview_kind: "none",
        },
        "postfx_vignette" => SettingDoc {
            title: "Vignette".into(),
            summary: "Cinematic corner darkening across general gameplay and cutscenes.".into(),
            value_name: cfg.postfx_vignette.label().into(),
            value_detail: "Off keeps corners brighter during night scenes.".into(),
            warning: None,
            preview_kind: "none",
        },
        "postfx_aim_vignette" => SettingDoc {
            title: "Aim and Speed Vignette".into(),
            summary: "Tunnels and darkens screen corners when aiming weapons or driving at high speed.".into(),
            value_name: cfg.postfx_aim_vignette.label().into(),
            value_detail: "Off patches the title's SPOTMETER aiming/speed branches in-memory at launch (no shader cache rebuild needed).".into(),
            warning: None,
            preview_kind: "none",
        },
        "postfx_dark_edges" => SettingDoc {
            title: "Dark Screen Edges".into(),
            summary: "Stealth, crouch, and low-health outer-edge darkening filter.".into(),
            value_name: cfg.postfx_dark_edges.label().into(),
            value_detail: "Auto follows the game; Off keeps peripheral vision unobstructed.".into(),
            warning: None,
            preview_kind: "none",
        },
        "postfx_heat_haze" => SettingDoc {
            title: "Heat Haze".into(),
            summary: "Atmospheric heat distortion shimmering over hot asphalt, vehicle exhausts, and sunlit horizons.".into(),
            value_name: cfg.postfx_heat_haze.label().into(),
            value_detail: "Off eliminates wavy screen refraction over bright horizons.".into(),
            warning: None,
            preview_kind: "none",
        },
        "early_depth" => SettingDoc {
            title: "Early Depth-Stencil Optimization".into(),
            summary: "Skips drawing what is hidden behind other objects. Saves graphics card time.".into(),
            value_name: if cfg.early_depth { "On" } else { "Off" }.into(),
            value_detail: if cfg.early_depth {
                "Recommended ON — avoids redundant pixel shading over occluded world geometry.".into()
            } else {
                "Disables early depth optimization (debug use only).".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "dstorage_hdd" => SettingDoc {
            title: "Storage & DirectStorage Reader Mode".into(),
            summary: "Reads game files in an order that suits a hard disk (HDD) rather than an SSD. Turn it on when the game is on an HDD.".into(),
            value_name: if cfg.dstorage_hdd_io { "HDD Sequential Mode" } else { "SSD Multi-Handle Mode" }.into(),
            value_detail: if cfg.dstorage_hdd_io {
                "Serializes and elevator-sorts RPF reads to stop mechanical seek thrashing and speed up HDD loading.".into()
            } else {
                "Queues concurrent NVMe/SATA I/O handles for fast SSD streaming — slow on spinning disks.".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "staging_mb" => SettingDoc {
            title: "DirectStorage Staging Buffer".into(),
            summary: "Memory set aside for game data on its way from the disk to the graphics card.".into(),
            value_name: format!("{} MB", cfg.dstorage_staging_mb),
            value_detail: format!(
                "Allocates {} MB of contiguous staging memory for sequential asset decompression bursts.",
                cfg.dstorage_staging_mb
            ),
            warning: None,
            preview_kind: "workload",
        },
        "stream_budget" => SettingDoc {
            title: "Stream Budget".into(),
            summary: "The memory the game streams texture levels and geometry into. Applies after restarting the game.".into(),
            value_name: if cfg.stream_budget_mb == 0 { "Auto".into() } else { format!("{} MB", cfg.stream_budget_mb) },
            value_detail: if cfg.stream_budget_mb == 0 {
                "The runtime picks the budget from the card's memory (1800 MB on 6 GB laptops with Auto-Optimize, raised on >=12 GB cards).".into()
            } else {
                format!(
                    "The game streams into {} MB. Lower values avoid WDDM spills on 6-8 GB laptops; higher values need more VRAM.",
                    cfg.stream_budget_mb
                )
            },
            warning: if hw.vram_mb <= 7_000 && (cfg.stream_budget_mb == 0 || cfg.stream_budget_mb > 2000) {
                Some("On 6 GB VRAM (RTX 3050/4050 Laptop), keep Stream Budget <= 1800 MB so Ada MFG + render targets never spill to system RAM.".into())
            } else if cfg.stream_budget_mb >= 5000 && hw.vram_mb < 10_000 {
                Some("This budget is high for this card's memory. Textures can be refused once the card is full; Auto is safer.".into())
            } else {
                None
            },
            preview_kind: "workload",
        },
        "kept_mips" => SettingDoc {
            title: "Kept Mip Cap".into(),
            summary: "Caps the memory kept for detail levels the game has let go, so they come back without a disk read. Applies after restarting the game.".into(),
            value_name: if cfg.kept_mips_mb == 0 { "Auto".into() } else { format!("{} MB", cfg.kept_mips_mb) },
            value_detail: if cfg.kept_mips_mb == 0 {
                "128 MB on 6 GB cards, 192 MB on 8 GB cards, and the runtime's own limit from the card's budget on larger cards.".into()
            } else {
                format!("Keeps at most {} MB of released detail levels in video memory.", cfg.kept_mips_mb)
            },
            warning: (cfg.kept_mips_mb >= 384 && hw.vram_mb < 8_500)
                .then(|| "A large cap on a card with 8 GB or less leaves less room for the stream pool and Frame Gen.".into()),
            preview_kind: "workload",
        },
        "hdd_layout" => SettingDoc {
            title: "HDD Optimized Layout".into(),
            summary: "Copies the ranges the game read during the last recorded load into one file in the cache folder, in read order, so the next load reads it front to back instead of seeking between archives. The game files are not changed.".into(),
            value_name: if cfg.hdd_layout_enabled { "On" } else { "Off" }.into(),
            value_detail: if cfg.hdd_layout_enabled {
                "A built layout is used from the next start. Ranges from a game file that changed since the build are read from the archive. Check Space shows the size, Build makes or resumes it, Hash Check compares it with the game files, Undo deletes it.".into()
            } else {
                "Loads read the archives directly, even when a layout is built.".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "zlib_unpack" => SettingDoc {
            title: "Unpacked Archives".into(),
            summary: "Reads the zlib requests of the archives you pick from inflated copies in a folder you choose, so the game skips the archive read and the inflate for them. Every run records which requests the game makes; Choose Archives unpacks the recorded ones. The game files are not changed.".into(),
            value_name: if cfg.zlib_unpack_enabled { "On" } else { "Off" }.into(),
            value_detail: if !cfg.zlib_unpack_enabled {
                "Zlib requests are read and inflated from the archives, even when unpacked files exist.".into()
            } else if cfg.zlib_unpack_dir.trim().is_empty() {
                "No folder chosen yet: open Choose Archives.".into()
            } else {
                format!(
                    "Unpacked files in {} are used from the next start. Requests of an archive that changed since it was unpacked, or that were not recorded, are read from the archive.",
                    cfg.zlib_unpack_dir.trim()
                )
            },
            warning: Some("Unpacked data is larger than the archive data. Use a folder on an SSD; on the same HDD as the game it can load slower.".into()),
            preview_kind: "workload",
        },
        "dlssg_sm86_sr" => SettingDoc {
            title: "RTX 20/30 DLSS Upscaler Speed-Up".into(),
            summary: "Runs the DLSS upscaler on RTX 20 and 30 cards with sdli1995's INT8 kernels instead of NVIDIA's FP16 ones. Performance is the faster tier, Precision the closer one to NVIDIA's picture. Used only when the upscaler is NVIDIA DLSS; the files come with Fetch dlssg_sm86 in Performance > Upscaler SDKs.".into(),
            value_name: match crate::sm86::sr_ini_mode(&cfg.dlssg_sm86_sr) {
                "Auto-PERF" => "Performance",
                "Auto-INT8" => "Precision",
                _ => "Off",
            }
            .into(),
            value_detail: if crate::sm86::sr_ini_mode(&cfg.dlssg_sm86_sr) == "Off" {
                "The DLSS upscaler runs as NVIDIA ships it.".into()
            } else if crate::sm86::sr_installed(&cfg.runtime_dir) {
                "Applies from the next start when the upscaler is NVIDIA DLSS.".into()
            } else {
                "Its files are not installed yet: fetch dlssg_sm86 in Performance > Upscaler SDKs.".into()
            },
            warning: (!hw.is_rtx_20_30()).then(|| "This card is not an RTX 20/30, so the setting has no effect.".to_owned()),
            preview_kind: "workload",
        },
        "dlssg_sm86" => SettingDoc {
            title: "RTX 20/30 Frame Generation (dlssg_sm86)".into(),
            summary: "Runs NVIDIA DLSS frame generation on RTX 20 and 30 cards through sdli1995's dlssg_sm86, loaded before DLSS starts. Its files are fetched in Performance > Upscaler SDKs. Used only when Frame Generation picks NVIDIA DLSS FG.".into(),
            value_name: if cfg.dlssg_sm86_enabled { "On" } else { "Off" }.into(),
            value_detail: if !cfg.dlssg_sm86_enabled {
                "dlssg_sm86 is not loaded (MIVC_DLSSG_SM86=0).".into()
            } else if crate::sm86::installed(&cfg.runtime_dir) {
                format!("dlssg_sm86 {} is installed and loads from the next start.", crate::sm86::RELEASE)
            } else {
                "Its files are not installed yet: fetch them in Performance > Upscaler SDKs.".into()
            },
            warning: (!hw.is_rtx_20_30()).then(|| "This card is not an RTX 20/30, so the setting has no effect.".to_owned()),
            preview_kind: "workload",
        },
        "ssd_shaders" => SettingDoc {
            title: "Shaders From SSD Copy".into(),
            summary: "With a copy of shaders.rpf in the cache folder (made from Choose Archives), the game reads shaders from the copy and the HDD warm-up of the original is skipped, so shader streaming runs on the SSD while textures stream from the HDD. The copy is used only while it matches the original's size and time.".into(),
            value_name: if cfg.ssd_shaders_enabled { "On" } else { "Off" }.into(),
            value_detail: if cfg.ssd_shaders_enabled {
                "The copy is used from the next start when it is present.".into()
            } else {
                "Shaders are read from the game folder; the copy is ignored (MIVC_SHADERS_COPY=0).".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "ssd_pipelines" => SettingDoc {
            title: "Pipelines On SSD".into(),
            summary: "Keeps compiled pipelines on the fastest SSD while the cache folder (textures, HDD layout) stays on a hard drive. On a 16 GB PC with a SATA SSD and a 7200 rpm drive, pipelines loaded at about 86 a second from the SSD and 25 a second from the HDD (launch to world 118 s against 601 s). Auto-Optimize turns it on when the cache folder is on a hard drive and an SSD has 25 GB free.".into(),
            value_name: if cfg.pipelines_on_ssd { "On" } else { "Off" }.into(),
            value_detail: if !cfg.pipelines_on_ssd {
                "Pipelines stay in the cache folder.".into()
            } else if let Some(l) = hw.fastest_ssd {
                format!("When the cache folder is on a hard drive, pipelines go to {l}:\\miamivice-cache\\<card>\\pipelines from the next start (MIVC_PIPELINE_CACHE_DIR). At the first start the game copies the ones already in the cache folder there, once. With the cache folder on an SSD nothing changes.")
            } else {
                "No SSD was found, so pipelines stay in the cache folder.".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "store_cap" => SettingDoc {
            title: "Texture Store Cap".into(),
            summary: "Caps the disk space for decoded textures kept in the cache folder between runs, so they load without being decoded again. Applies after restarting the game.".into(),
            value_name: if cfg.texture_store_cap_gb == 0 { "Auto".into() } else { format!("{} GB", cfg.texture_store_cap_gb) },
            value_detail: if cfg.texture_store_cap_gb == 0 {
                "2.5 GB with the HDD Sequential I/O Reader on, 256 GB otherwise. Writes pause while the cache drive has under 6 GB free.".into()
            } else {
                format!(
                    "Keeps at most {} GB of decoded textures. Writes pause while the cache drive has under 6 GB free.",
                    cfg.texture_store_cap_gb
                )
            },
            warning: None,
            preview_kind: "workload",
        },
        "stage_budget" => SettingDoc {
            title: "Per-Frame Texture Stage Budget".into(),
            summary: "Time each frame may spend moving new textures to the card: more loads textures sooner, less keeps frames smoother.".into(),
            value_name: format!("{} ms", cfg.texture_stage_ms),
            value_detail: format!(
                "Uploads up to {} ms of resident textures per tick before deferring the rest to avoid frame hitches.",
                cfg.texture_stage_ms
            ),
            warning: None,
            preview_kind: "workload",
        },
        "texture_catchup" => SettingDoc {
            title: "Bounded Texture Catch-Up".into(),
            summary: "Lets textures load in a short burst when a cutscene cuts to a new shot, so it shows fewer blurry textures.".into(),
            value_name: if cfg.texture_catchup { "On" } else { "Off" }.into(),
            value_detail: if cfg.texture_catchup {
                "Clears blurry cutscene textures slightly faster at the cost of occasional micro-hitches.".into()
            } else {
                "Recommended OFF — prevents sudden 200ms frame freezes during world streaming.".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "hdd_prefetch" => SettingDoc {
            title: "HDD Standby RAM Prefetch".into(),
            summary: "Warms Windows Standby RAM sequentially during the idle boot/menu window on mechanical HDDs (`MIVC_HDD_PREFETCH`) so world and cutscene loads stream from memory.".into(),
            value_name: if !cfg.dstorage_hdd_io {
                "Off (SSD)".into()
            } else if cfg.hdd_prefetch {
                "On".into()
            } else {
                "Off".into()
            },
            value_detail: if !cfg.dstorage_hdd_io {
                "Inactive when HDD Sequential I/O Reader is off (SSDs do not need sequential boot prefetch).".into()
            } else if cfg.hdd_prefetch {
                "Pre-warms recorded boot and cutscene ranges into Standby RAM without growing private process memory.".into()
            } else {
                "Disabled; reads boot and cutscene ranges directly on demand.".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "dstorage_workers" => SettingDoc {
            title: "DirectStorage I/O Workers".into(),
            summary: "Worker threads servicing DirectStorage archive reads and decompression (`MIVC_DSTORAGE_WORKERS`).".into(),
            value_name: if cfg.dstorage_workers == 0 {
                "Auto".into()
            } else {
                format!("{} threads", cfg.dstorage_workers)
            },
            value_detail: "Auto-Optimize tunes this per storage tier: 6-8 on NVMe SSD, 4-6 on SATA SSD, 3 on 7200 RPM HDD, and 2 on 5400 RPM HDD.".into(),
            warning: None,
            preview_kind: "workload",
        },
        "opt_record_priority" => SettingDoc {
            title: "Audio / Asset Stream Priority".into(),
            summary: "Keeps sequential DirectStorage asset/audio stream reads prioritized on spinning HDDs without starving other requests.".into(),
            value_name: if cfg.opt_record_priority { "On" } else { "Off" }.into(),
            value_detail: if cfg.opt_record_priority {
                "Recommended ON on HDDs: lowers background non-audio HDD I/O priority so voice & radio Opus decoding stays crackle-free.".into()
            } else {
                "Standard uniform stream scheduling across all pending asset reads.".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "opus_async" => SettingDoc {
            title: "Async Opus Audio Decode".into(),
            summary: "Offloads compressed Opus voice/radio decoding to background worker threads instead of blocking the audio thread.".into(),
            value_name: if cfg.opus_async { "On" } else { "Off" }.into(),
            value_detail: if cfg.opus_async {
                "Recommended ON: eliminates audio crackling and buffer underruns when textures stream from HDD.".into()
            } else {
                "Decodes Opus frames inline; increases sensitivity to CPU spikes.".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "lasting_live_wait_ms" => SettingDoc {
            title: "Live Pipeline Wait Cap".into(),
            summary: "Maximum milliseconds a live frame waits on newly seen non-cull shader pipelines after world entry.".into(),
            value_name: if cfg.lasting_live_wait_ms >= 4000 { "4000 ms (Full)".into() } else { format!("{} ms", cfg.lasting_live_wait_ms) },
            value_detail: if cfg.lasting_live_wait_ms <= 100 {
                "Caps mid-frame shader wait stalls at 50-100 ms while background workers finish compiling.".into()
            } else {
                "Allows up to full pipeline wait time; fewer missing materials on first sight, longer traversal pauses.".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "thin_threads" => SettingDoc {
            title: "Recording Workers (Subrender)".into(),
            summary: "Title command-list recording threads bound to P-cores (`MIVC_SUBRENDER_WORKERS`).".into(),
            value_name: if cfg.thin_threads == 0 { "Auto".into() } else { format!("{} threads", cfg.thin_threads) },
            value_detail: if hw.cpu_topology.is_hybrid {
                format!(
                    "Hybrid CPU ({}): title/recording threads bind to your {} P-threads ({} P-cores). Keep at 5 on 4P laptops or 6 on 6P CPUs to avoid P-core thrashing.",
                    hw.cpu_topology.summary_label(),
                    hw.cpu_topology.p_logical_cpus,
                    hw.cpu_topology.p_cores
                )
            } else {
                "5 matches title default; 6 matches 6C/12T CPUs; 8 uses full worker pool on 8C/16T+ CPUs.".into()
            },
            warning: (hw.cpu_topology.is_hybrid && hw.cpu_topology.p_cores <= 4 && cfg.thin_threads > 5)
                .then(|| "More than 5 recording threads on a 4 P-core hybrid laptop can contend with the main/GPU threads.".into()),
            preview_kind: "workload",
        },
        "pipeline_smooth" => SettingDoc {
            title: "Smooth PSO Compiles".into(),
            summary: "Bounds per-frame waits on newly seen graphics pipelines (`MIVC_PIPELINE_SMOOTH` + `MIVC_PIPELINE_WAIT_MS`).".into(),
            value_name: match cfg.pipeline_smooth.as_str() {
                "on" => "On (8 ms Bounded Wait)",
                "off" => "Off (Wait All)",
                _ => "Auto",
            }.into(),
            value_detail: "Auto enables 8 ms bounded waits on <=16 GB RAM, <=6 GB VRAM, HDDs, or AMD GPUs to stop multi-second Night PSO freezes while letting high-RAM NVMe rigs use runtime defaults.".into(),
            warning: None,
            preview_kind: "workload",
        },
        "pipeline_workers" => SettingDoc {
            title: "PSO Background Workers".into(),
            summary: "CPU threads preparing shaders while you play: more finishes sooner but leaves less CPU for the game.".into(),
            value_name: format!("{} threads", cfg.pipeline_workers),
            value_detail: format!(
                "Dedicates {} background threads to PSO creation so newly seen materials compile quickly.",
                cfg.pipeline_workers
            ),
            warning: None,
            preview_kind: "workload",
        },
        "skip_pipeline_hold" => SettingDoc {
            title: "Skip Startup Pipeline Hold".into(),
            summary: "Goes to the menu at once instead of waiting for shaders to be prepared. The first minutes may stutter.".into(),
            value_name: if cfg.skip_startup_pipeline_hold { "On" } else { "Off" }.into(),
            value_detail: if cfg.skip_startup_pipeline_hold {
                "Sets MIVC_HOLD_PIPELINES=0 to skip startup pipeline hold. Entering the world before queued PSOs finish can drop draws (black scene or 1-2 FPS) while PSOs compile on a single steady thread.".into()
            } else {
                "Waits for queued host pipelines before entering 3D so draws are not dropped at world load (recommended).".into()
            },
            warning: cfg.skip_startup_pipeline_hold.then(|| {
                "May cause black screen or 1-2 FPS right after loading while PSOs finish compiling; keeping Off is recommended.".into()
            }),
            preview_kind: "workload",
        },
        "vendor_cache" => SettingDoc {
            title: "Active GPU Cache Route".into(),
            summary: "Keeps NVIDIA and AMD shader caches apart, so switching cards needs no rebuild.".into(),
            value_name: cfg.vendor_cache_mode.label().into(),
            value_detail: match cfg.vendor_cache_mode {
                VendorCacheMode::AutoDetect => "Matches detected DXGI adapter wave width automatically.".into(),
                VendorCacheMode::Nvidia => "Routes shaders and pipelines to C:\\miamivice-cache\\nvidia (Wave32).".into(),
                VendorCacheMode::Amd => "Routes shaders and pipelines to C:\\miamivice-cache\\amd (Wave64).".into(),
            },
            warning: None,
            preview_kind: "workload",
        },
        "binary_cache" => SettingDoc {
            title: "Pipeline Binary Library".into(),
            summary: "Keeps prepared shaders on disk, so the next start is faster.".into(),
            value_name: if cfg.pipeline_binary_cache { "On" } else { "Off" }.into(),
            value_detail: if cfg.pipeline_binary_cache {
                "Significantly shortens subsequent launches and prevents repeat shader compilation stutters.".into()
            } else {
                "Rebuilds D3D12 pipelines fresh every session (not recommended).".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "preload_launch" => SettingDoc {
            title: "Verify Shaders Before Launch".into(),
            summary: "Checks at start that new shaders are prepared, so they do not stutter later.".into(),
            value_name: if cfg.preload_before_launch { "On" } else { "Off" }.into(),
            value_detail: if cfg.preload_before_launch {
                "Compiles missing shaders automatically before starting gameplay.".into()
            } else {
                "Boots immediately using existing shaders; compile missing shaders manually in Performance.".into()
            },
            warning: None,
            preview_kind: "workload",
        },
        "preset_family" => SettingDoc {
            title: "Preset Type".into(),
            summary: "Chooses which presets the Graphics Preset row offers: the consoles (Xbox Series X, Xbox Series S) or PC presets (Low, Medium, High, Ultra).".into(),
            value_name: if cfg.pc_presets { "PC" } else { "Console" }.into(),
            value_detail: if cfg.pc_presets {
                "Low to Ultra, every value from one table. Medium and up run the title as Series X."
            } else {
                "The settings the title uses on each console."
            }
            .into(),
            warning: None,
            preview_kind: "none",
        },
        "graphics_advanced" => SettingDoc {
            title: "Advanced Mode".into(),
            summary: "Adds an Advanced dropdown at the end of each section, with the in-game F1 menu options that belong to it.".into(),
            value_name: if cfg.graphics_advanced { "On" } else { "Off" }.into(),
            value_detail: "An option left at Preset keeps the value the preset writes. A choice made there is written to the game's settings.ini after the preset, at the next launch.".into(),
            warning: None,
            preview_kind: "none",
        },
        k if k.starts_with("adv_group:") => SettingDoc {
            title: "Advanced".into(),
            summary: "The in-game F1 menu options that belong to this section. Click to open or close the list.".into(),
            value_name: "Game options".into(),
            value_detail: "An option left at Preset keeps the value the preset writes. A choice made here is written to the game's settings.ini after the preset, at the next launch.".into(),
            warning: None,
            preview_kind: "none",
        },
        k if k.starts_with("adv:") => {
            let id = &k[4..];
            let value = cfg.advanced_options.get(id).cloned().unwrap_or_else(|| "Preset".into());
            match crate::config::game_options(&cfg.data_root).into_iter().find(|o| o.id() == id) {
                Some(o) => SettingDoc {
                    title: o.label.clone(),
                    summary: o.about.clone(),
                    value_name: value,
                    value_detail: format!(
                        "Set here, it applies at the next launch. In the F1 menu it applies {}.",
                        match o.applies.as_str() {
                            "now" => "while the game runs",
                            "reset" => "at the game's next frame reset, while it runs",
                            _ => "after restarting the game",
                        }
                    ),
                    warning: (o.section == "untested").then(|| "Its effect on PC has not been confirmed.".into()),
                    preview_kind: "none",
                },
                None => SettingDoc {
                    title: "Game Option".into(),
                    summary: "An option of the in-game F1 menu.".into(),
                    value_name: value,
                    value_detail: String::new(),
                    warning: None,
                    preview_kind: "none",
                },
            }
        }
        "dynamic_weather" => SettingDoc {
            title: "Dynamic Weather".into(),
            summary: "Changes the weather in free roam when the game's own cycle does not. Each change goes through the game's own transition, so rain and wetness blend in as usual. Applies after restarting the game.".into(),
            value_name: match cfg.dynamic_weather.as_str() {
                "on" => "On",
                "off" => "Off",
                _ => "Auto",
            }
            .into(),
            value_detail: match cfg.dynamic_weather.as_str() {
                "on" => "Picks the next weather every 20 to 40 in-game minutes: clear 40%, cloudy 30%, rain 15%, storm 10%, fog 5%.".into(),
                "off" => "Only the game's own weather cycle and missions change the weather.".into(),
                _ => "Runs only when the game's own cycle shows no change in the first 30 in-game minutes. Missions and cutscenes that set their own weather pause it.".into(),
            },
            warning: None,
            preview_kind: "none",
        },
        "first_person" => SettingDoc {
            title: "First-Person Camera Mode (F7)".into(),
            summary: "First-person view, switched on and off with F7 in game.".into(),
            value_name: if cfg.mod_first_person { "On" } else { "Off" }.into(),
            value_detail: if cfg.mod_first_person {
                "Starts in normal third-person camera; press F7 anytime in-game to toggle First-Person view.".into()
            } else {
                "First-Person Camera mod disabled (camera hook not loaded and F7 does nothing).".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "direct_mouse" => SettingDoc {
            title: "Direct 1:1 Mouse Camera Look".into(),
            summary: "The camera follows the mouse exactly, without the controller-stick feel.".into(),
            value_name: if cfg.mod_direct_mouse { "On" } else { "Off" }.into(),
            value_detail: if cfg.mod_direct_mouse {
                "Translates raw mouse deltas linearly for crisp PC-native aiming and look.".into()
            } else {
                "Uses default emulated right-stick response curve.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "map_mouse" => SettingDoc {
            title: "World Map Mouse Navigation".into(),
            summary: "Drag, point at and zoom the pause-menu map with the mouse.".into(),
            value_name: if cfg.mod_map_mouse { "On" } else { "Off" }.into(),
            value_detail: if cfg.mod_map_mouse {
                "Allows full PC mouse control across map waypoints and zoom tiers.".into()
            } else {
                "Restricts pause map navigation to standard controller pan controls.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "skip_intro" => SettingDoc {
            title: "Skip Boot Intro Sequence".into(),
            summary: "Skips the intro videos at start.".into(),
            value_name: if cfg.mod_skip_intro { "On" } else { "Off" }.into(),
            value_detail: if cfg.mod_skip_intro {
                "Jumps rapidly straight to the interactive title screen and Story mode menu.".into()
            } else {
                "Plays full boot splash sequence cleanly before entering the title screen.".into()
            },
            warning: None,
            preview_kind: "none",
        },
        "prompts" => SettingDoc {
            title: "On-Screen Button Prompts".into(),
            summary: "Which button icons the game shows: keyboard, Xbox or PlayStation.".into(),
            value_name: match cfg.mod_prompts.as_str() {
                "xbox" => "Xbox Icons",
                "playstation" => "PlayStation Icons",
                "keys" => "PC Keyboard Keycaps",
                _ => "Auto-Detect",
            }.into(),
            value_detail: match cfg.mod_prompts.as_str() {
                "xbox" => "Displays Xbox ABXY glyphs consistently regardless of active input device.".into(),
                "playstation" => "Displays DualSense Cross/Circle/Square/Triangle button glyphs.".into(),
                "keys" => "Displays keyboard keycaps across on-screen action prompts.".into(),
                _ => "Switches prompts dynamically between Controller and KB/M as you type or press pad buttons.".into(),
            },
            warning: None,
            preview_kind: "none",
        },
        _ => SettingDoc {
            title: "Settings".into(),
            summary: "Select or hover any setting row on the left to inspect its live effect.".into(),
            value_name: "Active".into(),
            value_detail: "Changes apply after clicking Save & Apply (or clicking the sidebar Save All icon).".into(),
            warning: None,
            preview_kind: "none",
        },
    }
}
