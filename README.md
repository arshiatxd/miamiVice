<h1 align="center">
  <br>
  <img src="assets/logo.png" alt="MiamiVice" width="380" />
  <br>
</h1>

<h4 align="center">An Xbox Series compatibility layer and desktop launcher for Windows, run from your own game files.</h4>

<p align="center">
  <a href="#features">Features</a> |
  <a href="#quick-start">Quick Start</a> |
  <a href="#in-game-shortcuts">Shortcuts</a> |
  <a href="#mods">Mods</a> |
  <a href="#system-requirements">Requirements</a> |
  <a href="#release-notes">Release Notes</a> |
  <a href="#credits">Credits</a> |
  <a href="#license">License</a>
</p>

MiamiVice is a Windows / DirectX 12 compatibility runtime (`MiamiViceRuntime.exe`, crates `mivc-*`) with a desktop launcher (`MiamiVice.exe`). The launcher picks settings for your PC, prepares shaders, manages SDKs, mods, co-op, and saves, and starts the game. It works on NVIDIA, AMD, and Intel graphics cards.

> [!IMPORTANT]
> **This repository contains no game files, keys, shaders or executables.** You supply your own copy, dumped from your own console. Nothing here removes DRM or connects to online services; translated shaders, caches and saves stay on your PC.

---

## Features

**Graphics & Upscaling**
- Upscaling: NVIDIA DLSS (`310.9.16`), AMD FidelityFX FSR (`2.4.0` — FSR 4 on supported AMD GPUs, else FSR 3.1), Intel XeSS (`3.0.2`), or Title Native. Experimental/optional DLLs (**DLSS 5 Neural Rendering** with editable scale & intensity, **DLSS Ray Reconstruction**, **Reflex 2 Frame Warp** + reach) are isolated to Optional SDKs (`dlss-nr\`, `dlss-nr-compat\`) and wired end-to-end when enabled.
- Frame generation: NVIDIA DLSS FG (RTX 40/50, and RTX 20/30 via [dlssg_sm86](https://github.com/sdli1995/dlssg_for_sm86) & [MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker)), AMD FSR 3 FG, Intel XeSS FG (`2x`–`4x`), and MiamiVice MVFG (`2x`–`8x`). **FG-aware frame lock** scales raw frame pacing by the active FG multiplier so displayed FPS locks cleanly at your target (`raw × fg_mult = cap`), and 3x/4x Streamline FG HUD telemetry reports live real + generated frames.
- Low latency & post-processing: NVIDIA Reflex (`Off | On | On + Boost`), AMD Anti-Lag 2, HDR, and wired `[Auto | Off | On]` switches for **Depth of field** (`MIVC_DEPTH_OF_FIELD`, shader stand-in bypass) and **Aim and speed vignette** (`MIVC_AIM_VIGNETTE`, in-memory PE patch) without invalidating compiled shader caches.
- Auto-Optimize & separate SSD/HDD profiles: classifies your drive (`StorageClass::{Ssd, Hdd}` / `StorageBase`) so SSD users get a fast parallel SSD profile (`FILE_FLAG_RANDOM_ACCESS`, dynamic staging floors, HOL bypass) while HDD users get a tuned streaming pipeline (`disk_concurrency=3` on 7200 RPM, `overlapped_qd=8`, `2 MiB` merge window, `150 ms` audio quiet window, enlarged small-asset cache up to `4096 MB`, and `512 MB` kept mips on `>=9.5 GB` VRAM). Also tunes tier-scaled VRAM headroom (`8.4 / 9.1 GB` target on 10 GB GPUs), customizable `keep_drawn_pipelines` / `pipeline_ram_floor_mb`, and resets stale `untested.*` `settings.ini` overrides automatically.

**Performance, Streaming & SDKs**
- Built-in shader translator with separate NVIDIA and AMD caches, live background shader/PSO counters, floating bottom-corner mini progress overlay, pipeline warm-up before play, and Pause / Resume / Cancel for every job.
- Pinned **Upscaler SDKs** manager with SHA-256 verification, multi-select batch Install / Delete, realtime download progress events, optional auto-update, non-blocking cached inspection, `···` per-SDK actions, and automatic **SDK Update Notifier** badge and banner.
- Compact in-game overlays: **F3 Performance Overlay** (`248×266` compact / `272×510` detailed) shows live real + generated FPS, active DLSS preset/RR/NR, FG engine/mult/backend (e.g. `DLSS 4x SL·sm86`), and Reflex/Frame Warp status; **F1/F10 Settings Menu** (`1160×690`, 80% transparent default) adds live-apply hints, VRAM/RAM/CPU/GPU impact badges, and launcher→in-game language sync.
- HDD sequential streaming mode: sweeps reads in disk order during loading, isolates audio and cutscene/Bink reads ahead of world textures with sequential read-ahead, and supports optional HDD layout & **Pipelines On SSD**.
- Client-preflight advisor: dismissible (`F9`) in-game banner and launcher Home strip warn with exact fixes for small page files, missing upscaler/FG DLLs, NVIDIA shader heap below 2048 MiB, outdated GPU drivers, cache on HDD, or stray proxy DLLs.

**Launcher, Controls, Co-op & Localization**
- **Steam-style Play / Running / Close Game button:** shows **Running** while the game is active and smoothly turns into a dark-red **Close Game** stop button on hover.
- **Launcher Window Behavior:** unified control in **Others** (`Keep Open` / `Minimize on Launch` / `Minimize to Tray`) with smooth hide/restore animations (`Open MiamiVice` / `Exit Launcher` tray menu).
- **PlayStation DualSense / DualShock 4 Customization:** a topbar PlayStation controller shortcut and dedicated customization card appear automatically when a PS4/PS5 controller is connected, featuring a Drift-Lift-inspired HSV RGB LED color wheel, preset swatches, Light Sensitivity/Brightness slider, Adaptive Triggers + Trigger Strength (`Strong (PS5) | Medium | Weak | Off`), PlayStation Input (`Auto | Native HID | SDL3`), and wired USB Haptics (`MIVC_DS_HAPTICS_USB`).
- **Localization:** Full 11-language launcher localization (English, German, Spanish, French, Polish, Portuguese (Brazil), Turkish, Simplified Chinese, Traditional Chinese, **Persian (`fa`)**, and **Arabic (`ar`)**) with RTL mirroring, contextual glyph shaping, and automatic launcher → in-game F1/F10/HUD language sync.
- **Controls & Remapping:** DualSense, DualShock 4, Xbox Series, Xbox 360, and RDR2 + GTA V hybrid PC keyboard & mouse defaults with tap/hold triggers, dual binds, and matching on-screen prompt overlays.
- **Native 2-PC UDP Co-op:** built-in LAN/direct-UDP free-roam sync (`mivc_coop.asi` via ScriptHook VI `v0.8.1`) accessible from the in-game **F1 Settings → Co-op** tab and Mod Manager.
- **Save Manager:** Save editor, bidirectional **PS5 ↔ Xbox Series ↔ MiamiVice (v2)** save converter, one-click backups/restore, and experimental Xbox cloud saves.
- **Mod Manager:** install, toggle, update, and remove mods & script hooks; supports browsing and drag-and-drop for `.zip` (including multi-folder `plugins/` + `scripts/` packages), `.dll`, and `.asi` packages with SHA-256 checks, Windows Defender scanning, and clean multi-file uninstall.
- Panel and global **Revert** buttons (sidebar/theme chrome never marks saved settings dirty), segmented switches, bright-contrast ComboBoxes, dark and light themes, guided tour, updater, and uninstaller.

---

## Quick Start

1. Download `MiamiVice-Setup-v1.2.0.exe` or `MiamiVice-v1.2.0-win64.zip` from [Releases](https://github.com/arshiatxd/miamiVice/releases) and install it, preferably on an SSD.
2. Start `MiamiVice.exe`. A short tour shows where everything is.
3. Click **Play** and pick the folder with `game_scarlett_master.exe`. Cache and save folders default to your fastest SSD unless you choose others.
4. *(Optional)* In **Performance > Upscaler SDKs**, install Core SDKs (NVIDIA DLSS, NVIDIA Streamline, Universal MFG-Unlocker) or Optional SDKs (DLSS Ray Reconstruction, Reflex 2 Frame Warp, DLSS 5, DLSS INT8, AMD FidelityFX, Intel XeSS, SDL3).
5. *(NVIDIA, recommended)* Raise the driver's shader heap to 2048 MiB once against `0x887A0005` crashes: in-game (`F1` → **Memory & Driver Heap**) or from an Administrator PowerShell: `.\MiamiViceRuntime.exe nv-profile --mb 2048`.
6. In **Performance**, run **Compile All + Warm** to prepare shaders before the first run.
7. In **Graphics & Display**, click **Auto-Optimize**, then **Play**.

<details>
<summary>Building from source (Rust / MSVC)</summary>

Needs Windows 10/11 64-bit, the MSVC Build Tools, and the Rust toolchain in `rust-toolchain.toml`.

```powershell
cargo build --release -p mivc --bin MiamiViceRuntime
cargo build --release --manifest-path launcher\Cargo.toml
```

The runtime is `target\release\MiamiViceRuntime.exe`; the launcher, setup, and uninstaller are in `launcher\target\release`.

</details>

---

## In-Game Shortcuts

| Key | What it does |
| :--- | :--- |
| `F1` (or `F10`) | MiamiVice settings menu: display, upscaling & frame generation, frames, controls (KB/M & Gamepad), Co-op, HUD, memory, loaded mods |
| `F3` (or `F9`) | Performance overlay: frame rate, frame times, CPU, GPU, video memory, and controller status |
| `F7` | First-person view (when the First-Person mod is on) |
| `F8` | Vehicle camera auto-center on or off |
| `F2` | Kerosene mod menu (when installed) |
| `F4` | VISE menu, or the ScriptHook VI sample trainer (when installed; use one at a time) |
| `F5` | Modmee Character Editor (when installed) |

On a controller the F1 menu opens with View + Menu, or LB + RB + View.

---

## Mods

The Mod Manager's **Script Hooks & Mods** card installs these from their official releases. A mod that needs a hook is greyed out until that hook is installed and on.

| Mod | What it is | Needs | Key | License |
| :--- | :--- | :--- | :--- | :--- |
| [ScriptHook VI](https://github.com/jamubc/ScriptHookVI/releases) by modpapi / jamubc | Script hook and native SDK for `.asi` script mods (manual alternative release page; required for `mivc_coop.asi`) | - | F4 | GPL-3.0 |
| [ViceHook](https://github.com/0x000NULL/vicehook) by 0x000NULL | Active script hook, `.asi` loader, ViceMenu, and Lua/Luau/JS runtime (`v0.28.1`) | - | - | MIT |
| [Kerosene](https://github.com/ACDevkit/Kerosene) by ACDevkit | Story-mode mod menu and trainer (includes ViceHook) | - | F2 | MIT |
| [VISE](https://github.com/letilav0/VISE) by letilav0 | Script extender for C++ and Luau plugins, with menu and KB/M plugin | - | F4 | MIT |
| [Modmee Character Editor](https://github.com/Modmee/modmee-character-editor) by Modmee | Character editor: body, hair, clothes, and full looks | VISE | F5 | GPL-3.0 |
| [No Top Gradient](https://gta6-mods.fr/en/no-top-gradient/) by SCRAT | Removes the dark gradient at the top of the screen | - | - | not stated |

Other `.zip`, `.dll`, and `.asi` mods can be added via **Install Mod** or drag-and-drop. For Smooth Motion on RTX 30, see [NVSmooth30](https://www.nexusmods.com/site/mods/2344). Close the game before installing, switching, or removing a mod.

---

## System Requirements

Windows 10/11 64-bit and a DirectX 12 graphics card are needed on every tier. The game is primarily CPU-bound, so CPU single-thread and cache performance matter most.

| Tier | CPU | RAM | Graphics card | Storage | What to expect |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Minimum** | 6 cores / 12 threads with AVX2 (Ryzen 5 3600, Core i5-10400) | 16 GB | 6 GB (RTX 2060, RTX 4050 Laptop, RX 5700) | SATA SSD (an HDD works, with longer loads) | Xbox Series S or Low at 1080p upscaled, 2048 texture cap: ~10–17 fps raw, 2x–4x with Frame Generation |
| **Playable** | Core i5-12400HX, Ryzen 5 5600X or newer | 24 GB | 6 to 10 GB (RTX 4050 Laptop, RTX 3080) | NVMe SSD | Xbox Series S at 1080p DLSS Quality: 26–30+ fps raw, 55–68 fps with 2x Frame Generation |
| **High** | Ryzen 7 7800X3D, Core i5-12600K or newer | 32 GB | 12 to 16 GB (RTX 4070+, RX 6800 XT, RX 9070 XT) | NVMe SSD | Xbox Series X, High or Ultra; ray tracing needs 12 GB+ VRAM |

### What Auto-Optimize picks for your memory

| Video memory | System RAM | Console mode | Texture cap | Resolution | Ray tracing |
| :--- | :--- | :--- | :--- | :--- | :--- |
| Under 5.5 GB | any | Xbox Series S | 1024 | 720p upscaled | off |
| 5.5 to 10 GB | 16 GB or less, or game on an HDD | Xbox Series S | 2048 | 1080p upscaled | off |
| 8 to 10 GB | more than 16 GB, game on an SSD | Xbox Series X | 2048 | 1080p upscaled | off |
| 10 to 15 GB | 16 GB or less | Xbox Series S | 2048 | 1080p | off |
| 12 GB or more | more than 16 GB, more than 12 CPU threads | Xbox Series X | full | 1080p (1440p from 12–14 GB, 4K from 20 GB on SSD) | on with DXR GPU |

- **Page file:** keep at least 8–16 GB on an SSD (16 GB with 16 GB RAM).
- **Free space:** MiamiVice takes ~0.2 GB. Keep 15 GB free on the cache drive (warns below 15 GB; texture store pauses below 6 GB).

---

## Release Notes

Patch notes for each version are on the [Releases](https://github.com/arshiatxd/miamiVice/releases) page (latest: [v1.2.0 release notes](docs/release-notes/v1.2.0.md), archive in [docs/release-notes](docs/release-notes)).

### Verified Hardware Benchmark (Ryzen 5 3600X 6C/12T · 16 GB RAM · RTX 3080 10 GB · 7200 RPM HDD)

| Mode (Scale / Scene) | Boot → Settled World | HUD FPS (Real / Shown · Ratio) | Frametime (avg) | VRAM / RAM | Visual / Stability Checks |
|---|---|---|---|---|---|
| **v1.2.0 baseline (`run3`, 4x FG, `en`, earlier baseline)** | `259.2 s` | `10.48` avg (`10.5–11.7` steady) | `101.5 ms` | `5.37–5.39 GB` / `6.61–6.90 GB` | `max_drop=13`, HUD missed Streamline FG |
| **v1.2.0 Optimized Streaming (`run4`, 4x FG, `en`)** | `149.5 s` | `12.47` avg (`94` windows) · `14 (+43)=58` HUD | `82.2 ms` | `4.81 GB` (`8.4/9.1` target) / `6.23 GB` | `max_drop=0`, live `DLSS 4x SL·sm86`, zero 8×8 artifacts |
| **v1.2.0 Persian + 3x FG (`run5`, 3x FG, `fa`)** | `117.4 s` | `14.89` avg (`16.5–17.1` peak) · `16 (+32)=48` HUD | `76.4 ms` | `4.39–4.58 GB` / `5.60–5.79 GB` | Full Persian HUD synced, `7` slow audio warnings |
| **v1.2.0 Compact + FG Lock (`run6`, 4x FG, `FrameLock=40`, `en`)** | `179.5 s` | `10.0` locked (`10+30=40` HUD) · `13.1–13.3` FG off | `100.0 ms` locked / `75.2 ms` FG off | `4.47 GB` (`8.4/9.1` target) / `6.04 GB` | Compact F3 HUD verified, FG-aware cap exact, `kept_mips=512`, `7` slow audio warnings |
| **v1.1.9 Auto-Optimize** (`1080p` DLSS Quality `0.67` · `2x` DLSS FG · `30` cap · RT Off) | `116.9 s` | `17.2` avg (`12.8–29.7`) / `26–30 FPS` (`2x` capped) | `60.3 ms` avg (`33.0 ms` Pause/Map) | `5.27–5.32 GB` / `6.17–6.62 GB` | Zero FG ghosting, `0` dropped draws after warm-up |

---

## Credits

MiamiVice builds on the work of these projects and their authors:

**Runtime & Launcher**
- [Marvisak/VIctory](https://github.com/Marvisak/VIctory): the original Xbox Series compatibility layer MiamiVice builds on.
- [iceboerg00/larp-amd](https://github.com/iceboerg00/larp-amd): AMD Radeon support and Intel XeSS frame generation.
- [arshiatxd/Drift-Lift](https://github.com/arshiatxd/Drift-Lift): PlayStation DualSense / DualShock 4 LED RGB wheel and controller customization design.

**Frame Generation, Upscaling & Input SDKs**
- [NVIDIA/DLSS](https://github.com/NVIDIA/DLSS) & [NVIDIA-RTX/Streamline](https://github.com/NVIDIA-RTX/Streamline): official DLSS, Ray Reconstruction, Reflex, and Streamline DLLs.
- [dashdogy/MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker): Universal MFG-Unlocker for DLSS frame generation on RTX 20/30/40 cards.
- [ShyVortex/dlss-unlocked](https://github.com/ShyVortex/dlss-unlocked) (MIT): DLSS 5 Neural Rendering & openNR compatibility packaging.
- [sdli1995/dlssg_for_sm86](https://github.com/sdli1995/dlssg_for_sm86) (MIT): DLSS INT8 accelerator & frame generation on RTX 20/30.
- [ItsAdeline/NVSmooth30](https://github.com/ItsAdeline/NVSmooth30) (MIT): Smooth Motion on RTX 30.
- [GPUOpen-LibrariesAndSDKs/FidelityFX-SDK](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK): AMD FidelityFX FSR upscaling and frame generation.
- [intel/xess](https://github.com/intel/xess): Intel XeSS SDK (fetched unmodified under the Intel Simplified Software License).
- [libsdl-org/SDL](https://github.com/libsdl-org/SDL): SDL3 controller HID, haptics, and DualSense support.
- The Anti-Lag 2 integration came to larp-amd via RedHex; the DSP gain switch is an idea from the Gimzzy build.

**Mods and Saves**
- [jamubc/ScriptHookVI](https://github.com/jamubc/ScriptHookVI), [0x000NULL/vicehook](https://github.com/0x000NULL/vicehook), [ACDevkit/Kerosene](https://github.com/ACDevkit/Kerosene), [letilav0/VISE](https://github.com/letilav0/VISE), [Modmee/modmee-character-editor](https://github.com/Modmee/modmee-character-editor), and SCRAT for No Top Gradient. Mods keep their authors' credits and license files in their install folders.
- [LotteWS/Xbox-Save-Transfer](https://github.com/LotteWS/Xbox-Save-Transfer) (GPL-3.0): Xbox cloud saves.

---

## License

Licensed under the **GNU General Public License v3.0 or later**; see [LICENSE](LICENSE). Asset compliance is checked with `cargo xtask policy` (see [docs/asset-policy.md](docs/asset-policy.md)).
