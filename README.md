<h1 align="center">
  <br>
  <img src="launcher/assets/logo.png" alt="MiamiVice" width="380" />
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
- Upscaling: NVIDIA DLSS (`310.9.16`), AMD FidelityFX FSR (`2.4.0` — FSR 4 on supported AMD GPUs, else FSR 3.1), Intel XeSS (`3.0.2`), or Title Native. Experimental/optional DLLs (**DLSS 5 Neural Rendering**, **DLSS Ray Reconstruction**, **Reflex 2 Frame Warp**) are isolated to Optional SDKs (`dlss-nr\`, `dlss-nr-compat\`) so they do not alter active DLSS paths unless explicitly staged.
- Frame generation: NVIDIA DLSS FG (RTX 40/50, and RTX 20/30 via [dlssg_sm86](https://github.com/sdli1995/dlssg_for_sm86) & [MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker)), AMD FSR 3 FG, Intel XeSS FG (`2x`–`4x`), and MiamiVice MVFG (`2x`–`8x`). Auto-Optimize caps Frame Generation at `2x` on `<=6C/12T` CPUs or mechanical HDDs to eliminate FG ghosting, and HUD elements stay out of generated frames.
- Low latency & post-processing: NVIDIA Reflex (`Off | On | On + Boost`), AMD Anti-Lag 2, HDR, and wired `[Auto | Off | On]` switches for **Depth of field** (`MIVC_DEPTH_OF_FIELD`, shader stand-in bypass) and **Aim and speed vignette** (`MIVC_AIM_VIGNETTE`, in-memory PE patch) without invalidating compiled shader caches.
- Auto-Optimize: reads your discrete GPU, VRAM, hybrid P/E-core CPU, RAM, refresh rate, and drive tier to tune resolution, upscaler, frame generation pacing, shadows, world density, HDD/SSD streaming, `3600` MB budget / `256` MB kept mips on 8–10 GB + `<=16 GB` RAM systems, and resets stale `untested.*` `settings.ini` overrides automatically.

**Performance, Streaming & SDKs**
- Built-in shader translator with separate NVIDIA and AMD caches, live background shader/PSO counters, floating bottom-corner mini progress overlay, pipeline warm-up before play, and Pause / Resume / Cancel for every job.
- Pinned **Upscaler SDKs** manager with SHA-256 verification, non-blocking cached inspection, `···` per-SDK actions, and automatic **SDK Update Notifier** badge and banner.
- HDD sequential streaming mode: sweeps reads in disk order during loading, isolates audio and cutscene/Bink reads ahead of world textures with sequential read-ahead, and supports optional HDD layout & **Pipelines On SSD**.
- Client-preflight advisor: dismissible (`F9`) in-game banner and launcher Home strip warn with exact fixes for small page files, missing upscaler/FG DLLs, NVIDIA shader heap below 2048 MiB, outdated GPU drivers, cache on HDD, or stray proxy DLLs.

**Launcher, Controls, Co-op & Localization**
- **Steam-style Play / Running / Close Game button:** shows **Running** while the game is active and smoothly turns into a dark-red **Close Game** stop button on hover.
- **Launcher Window Behavior:** unified control in **Others** (`Keep Open` / `Minimize on Launch` / `Minimize to Tray`) with smooth hide/restore animations (`Open MiamiVice` / `Exit Launcher` tray menu).
- **PlayStation DualSense / DualShock 4 Customization:** a topbar PlayStation controller shortcut and dedicated customization card appear automatically when a PS4/PS5 controller is connected, featuring a Drift-Lift-inspired HSV RGB LED color wheel, preset swatches, Light Sensitivity/Brightness slider, Adaptive Triggers + Trigger Strength (`Strong (PS5) | Medium | Weak | Off`), PlayStation Input (`Auto | Native HID | SDL3`), and wired USB Haptics (`MIVC_DS_HAPTICS_USB`).
- **Localization (`* work in progress`):** 11-language framework (English, German, Spanish, French, Polish, Portuguese (Brazil), Turkish, Simplified Chinese, Traditional Chinese, **Persian (`fa`)**, and **Arabic (`ar`)**) with RTL mirroring and contextual glyph shaping.
- **Controls & Remapping:** DualSense, DualShock 4, Xbox Series, Xbox 360, and RDR2 + GTA V hybrid PC keyboard & mouse defaults with tap/hold triggers, dual binds, and matching on-screen prompt overlays.
- **Native 2-PC UDP Co-op:** built-in LAN/direct-UDP free-roam sync (`mivc_coop.asi` via ScriptHook VI `v0.8.1`) accessible from the in-game **F1 Settings → Co-op** tab and Mod Manager.
- **Save Manager:** Save Garage editor, bidirectional **PS5 ↔ Xbox Series ↔ MiamiVice (v2)** save converter, one-click backups/restore, and experimental Xbox cloud saves.
- **Mod Manager:** install, toggle, update, and remove mods & script hooks; supports browsing and drag-and-drop for `.zip`, `.dll`, and `.asi` packages with SHA-256 checks, Windows Defender scanning, and clean multi-file uninstall.
- Panel and global **Revert** buttons (sidebar/theme chrome never marks saved settings dirty), segmented switches, bright-contrast ComboBoxes, dark and light themes, guided tour, updater, and uninstaller.

---

## Quick Start

1. Download `MiamiVice-Setup-v1.1.9.exe` or `MiamiVice-v1.1.9-win64.zip` from [Releases](https://github.com/arshiatxd/miamiVice/releases) and install it, preferably on an SSD.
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
| [ScriptHook VI](https://github.com/modpapi/scripthook-vi) by modpapi | Script hook and native SDK (`v0.8.1`) for `.asi` script mods, with a sample trainer | - | F4 | GPL-3.0 |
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

Patch notes for each version are on the [Releases](https://github.com/arshiatxd/miamiVice/releases) page (latest: [v1.1.9 release notes](docs/release-notes/v1.1.9.md), archive in [docs/release-notes](docs/release-notes)).

### Verified Hardware Benchmark (Ryzen 5 3600X 6C/12T · 16 GB RAM · RTX 3080 10 GB · 7200 RPM HDD)

| Mode (Scale / Scene) | Loading Screen (Launch → World) | HUD FPS (Real / Shown · Ratio) | Prepare / Frametime | VRAM / RAM | Visual / Stability Checks |
|---|---|---|---|---|---|
| **v1.1.9 Auto-Optimize** (`1080p` DLSS Quality `0.67` · `2x` DLSS FG · `30` cap · RT Off · Active traversal + Pause/Map) | `116.9 s` *(full boot + menus → world; `212–269 s` pre-v1.1.1)* | `17.2` avg (`12.8–29.7`) / `26–30 FPS` (`2x` capped) | `8.6 ms` avg / `60.3 ms` avg (`33.0 ms` in Pause/Map) | `5.27–5.32 GB` (`8.5 GB` cap) / `6.17–6.62 GB` | Zero FG ghosting, crisp textured roads/NPCs, instant Pause & Map open/close (`30 FPS`), `0` dropped draws after warm-up, `0` warnings/errors |
| `1440p` DLSS Quality (`0.67`, Daylight · `4x` DLSS FG) | `~62–65 s` *(story load on warm HDD)* | `17 (66) FPS` (`3.88x`) | `7.3–8.1 ms` / `51.6–54.3 ms` `draw_desc` | `7.36 GB` | Zero stalls (`PipelineWait=0`), clean shadows |
| `1440p` DLSS Balanced (`0.58`, Daylight · `4x` DLSS FG) | `~62–65 s` *(story load on warm HDD)* | `15 (53) FPS` (`3.53x`) | `8.0–9.5 ms` / `55.4–57.5 ms` `draw_desc` | `6.84 GB` | Smooth 4x cadence, zero banding |
| `1440p` DLSS Performance (`0.50`, Daylight · `4x` DLSS FG) | `~63.4 s` *(story load on warm HDD)* | `17 (66) FPS` (`3.88x`) | `7.3–8.5 ms` / `52.4–54.8 ms` `draw_desc` | `7.02 GB` | Crisp edges, `0` errors / `0` spilling |
| `1440p` DLSS Quality (`0.67`, Night `23:15` + RT ON · `4x` DLSS FG) | `~62–65 s` *(story load on warm HDD)* | `17 (65)` / `17 (64) FPS` (`3.76–3.82x`) | `7.8–8.4 ms` / `59.7–61.3 ms` `draw_desc` | `7.01 GB` | Zero Night `20s` stalls, zero RT shadow flicker |

---

## Credits

MiamiVice builds on the work of these projects and their authors:

**Runtime & Launcher**
- [Marvisak/VIctory](https://github.com/Marvisak/VIctory): the original Xbox Series compatibility layer MiamiVice builds on.
- [iceboerg00/larp-amd](https://github.com/iceboerg00/larp-amd): AMD Radeon support and Intel XeSS frame generation.
- [arshiatxd/Drift-Lift](https://github.com/arshiatxd/Drift-Lift): PlayStation DualSense / DualShock 4 LED RGB wheel and controller customization design.
- [skuza-oss/vodka](https://github.com/skuza-oss/vodka): Reflex 2 Latewarp runtime packaging and runtime optimizations.
- [larpcity/larp](https://github.com/larpcity/larp), [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp), and [Androtim/MiniXS](https://github.com/Androtim/MiniXS): community compatibility research and fixes.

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
- [modpapi/scripthook-vi](https://github.com/modpapi/scripthook-vi), [ACDevkit/Kerosene](https://github.com/ACDevkit/Kerosene), [letilav0/VISE](https://github.com/letilav0/VISE), [Modmee/modmee-character-editor](https://github.com/Modmee/modmee-character-editor), and SCRAT for No Top Gradient. Mods keep their authors' credits and license files in their install folders.
- [NotHGM/save-garage](https://github.com/NotHGM/save-garage) (GPL-3.0 with the additional terms in [docs/notices/save-garage-NOTICE.txt](docs/notices/save-garage-NOTICE.txt)): save editor time of day, health, armour, ammo, consumable, and cheat edits ported from Save Garage 1.56.0 (modified for MiamiVice; not officially supported by NotHGM). Cheat table from EizoVoid's [GTA-VI-61-CheatCodes-Unlocker](https://github.com/Eizovoid/GTA-VI-61-CheatCodes-Unlocker) (GPL-3.0). Support the original at https://savegarage.dev/support.
- [LotteWS/Xbox-Save-Transfer](https://github.com/LotteWS/Xbox-Save-Transfer) (GPL-3.0): Xbox cloud saves.

Based on Save Garage by NotHGM (https://github.com/NotHGM/save-garage)

---

## License

Licensed under the **GNU General Public License v3.0 or later**; see [LICENSE](LICENSE). Asset compliance is checked with `cargo xtask policy` (see [docs/asset-policy.md](docs/asset-policy.md)).
