<h1 align="center">
  <br>
  <img src="assets/logo.png" alt="MiamiVice" width="380" />
  <br>
</h1>

<h4 align="center">An optimized Xbox Series compatibility layer and desktop launcher for Windows, built from your own files.</h4>

<p align="center">
  <a href="#status">Status</a> |
  <a href="#quick-start">Quick Start</a> |
  <a href="#the-launcher">Launcher</a> |
  <a href="#hardware-requirements">Requirements</a> |
  <a href="#benchmarks">Benchmarks</a> |
  <a href="#whats-changed">Changes</a> |
  <a href="#credits">Credits</a> |
  <a href="#license">License</a>
</p>

MiamiVice is a fork of [VIctory](https://github.com/Marvisak/VIctory) combining selective upstream runtime optimizations, AVX2 CPU hot-path improvements, full keyboard and mouse controls, a live save-container editor, and a lightweight native desktop launcher (`MiamiVice.exe`).

> [!IMPORTANT]
> **This repository contains no game files, keys, shaders, or executables.** You must supply your own legally obtained copy with its files already readable on disk. Nothing in this repository decrypts DRM or connects to online services. Everything generated at runtime (translated shaders, pipeline caches, and saves) stays local on your PC.

---

## Status

Playable in the open world on Windows 10/11 (64-bit) with DirectX 12. Performance is currently **CPU-bound** on command-list translation and memory synchronization, scaling strongly with single-thread CPU IPC and NVMe storage speed.

| Area | Current State |
| :--- | :--- |
| **Raw Frame Rate** | **13.9 - 14.7 fps** outdoor gameplay and **10.3 - 10.9 fps** steady interiors on a 6-core Zen 2 CPU (720p DLSS Performance, no Frame Generation); higher-IPC CPUs (Zen 3 / Alder Lake+) reach **20 - 30+ fps** |
| **Shaders & PSOs** | Ahead-of-time DXIL translation and D3D12 PSO warm-up built directly into the launcher, with isolated NVIDIA (`Wave32`) and AMD (`Wave64`) caches |
| **Upscaling & FG** | Optional NVIDIA DLSS Super Resolution, AMD FSR, and DLSS / FSR 3 Frame Generation via official SDK fetch scripts |
| **Controls** | Controller, Keyboard & Mouse, or **Both** active simultaneously with customizable action keybinds (`victory-keybinds.cfg`) |
| **Save Manager** | Live `ASAV` / `JSAV` inspection and editing (cash, relationship, criminal status, clock, character stats, outfits) with automatic backups and zero bundled keys |
| **Known Issues** | Mechanical HDDs cause long initial loads and streaming pauses during area transitions; steady 30+ raw fps requires strong single-thread CPU performance |

---

## Quick Start

1. **Install or extract MiamiVice** from the [Releases](https://github.com/arshiatxd/miamiVice/releases) page (run `MiamiVice-Setup-v1.0.5.exe` or extract `MiamiVice-v1.0.5-win64.zip` to a local folder, preferably on an SSD).
2. **Launch `MiamiVice.exe`**: On your first launch, an interactive spotlight tour guides you through the main controls.
3. **Select your game directory**: Open **Game & Paths** and click **Auto-Detect** (or **Browse**) to point to your local `game_scarlett_master.exe` folder. MiamiVice automatically detects your fastest SSD/NVMe drive and sets your Shader/PSO Cache and Save folders there unless you customize them.
4. *(Optional)* **Install Upscaler SDKs**: Open **Performance** -> **Upscaler SDKs** and run **NVIDIA DLSS** (`Get-NVIDIA-DLSS.cmd`) or **AMD FSR** (`Get-AMD-FSR.cmd`) to fetch official binaries locally.
5. **Compile Shaders & Warm PSOs**: In **Performance**, click **Compile Shaders Only** (or **Compile All + Warm** / **Warm Active PSOs**) to build your GPU shader and pipeline cache upfront and avoid multi-minute in-game compilation pauses.
6. **Optimize Graphics & Display**: Open **Graphics & Display** and click **Auto-Optimize** (sets recommended resolution, compatible upscaler, frame generation multiplier, and console preset for your GPU/CPU/VRAM), or customize settings manually and click **Apply / Save** (or use the floating floppy-disc **Save All** button).
7. **Press Play**: Use `F1` in-game for the runtime Settings menu, `F2` for the live Mod Menu (when enabled), and `F3` for the live Performance & VRAM HUD.

CLI launch scripts (`scripts\run_sx.cmd` and `scripts\run_ss.cmd`) are also included if you prefer launching without the GUI.

<details>
<summary>Building from source (optional, for developers)</summary>

Requires Windows 10/11 (64-bit), MSVC build tools, and the Rust toolchain pinned in `rust-toolchain.toml`.

```powershell
# Runtime (dist profile enables fat LTO, single codegen unit, and x86-64-v3 AVX2)
cargo build --profile dist --bin victory
copy target\dist\victory.exe target\release\victory.exe

# Desktop launcher (size-optimized release build)
cargo build --release --bin MiamiVice --manifest-path launcher\Cargo.toml
copy launcher\target\release\MiamiVice.exe .\MiamiVice.exe
```

</details>

---

## The Launcher

`MiamiVice.exe` is a compact native desktop launcher with Light and Dark themes, collapsible sidebar with header tab icons, interactive first-launch product tour, and bidirectional `F1` / `F2` / `F3` runtime integration:

- **Home & Quick Settings:** One-click Play button, quick-settings popover (Preset, Display Mode, Resolution, Upscaler, Frame Gen, GPU Cache Route, Frame Lock, Auto-Optimize), theme toggle, and GitHub update notifier.
- **Graphics & Display:** Console-style settings UI with value-reactive explanations, resolution scaling (480p through 4K and display-supported modes), NVIDIA DLSS / AMD FSR / Title Native lockouts, Frame Generation (`2x`, `3x`, `4x`, `8x`) with compatibility notices, ray-tracing toggles, and CPU-bound controls (population density, CPU draw-call boost).
- **Performance:** Merged Built-In Shader & Pipeline Compiler dashboard (shader count, warmed PSOs, PSO health, pause/resume and cancel controls with progress bar), NVIDIA & AMD vendor cache management, Upscaler SDK installers, and quick folder shortcuts.
- **Game & Paths:** Automatic executable detection, hardware diagnostics (GPU, VRAM, AVX2, SSD/HDD), and automatic SSD routing for cache and save directories.
- **Controls & Keybinds:** Supports Controller Only, Keyboard & Mouse Only, and Both simultaneously; DualSense (USB/Bluetooth HID) and Xbox live controller detection with click-to-map button binding; and 6-context Tap / Hold action keybind editing (`On Foot`, `In Vehicle`, `Aiming / Combat`, `Smartphone / Apps`, `Companion / NPC`, `Menus & Shortcuts`).
- **Save Manager:** Lists detected save containers (`SARC*`), reads live finances, relationship and criminal icon meters, world clock, outfits, health, stamina, and attributes, and creates automatic slot backups before writing.
- **Mod Manager & Others:** Toggles optional in-game QoL/Mod Manager features (`F2` Mod Menu, first-person toggle, trainer controls), desktop shortcut installer, resizable collapsible Runtime Log with `Open Logs Folder`, and persistent **Save All** indicator.

---

## Hardware Requirements

These requirements reflect **real measured behavior** rather than idealized targets. Because the runtime translates tens of thousands of console GPU calls per frame on the host CPU, **single-thread CPU IPC and fast SSD storage matter far more than raw GPU horsepower**.

### Minimum (Bootable / ~10 - 15 Raw FPS)
- **OS:** Windows 10 / 11 (64-bit)
- **CPU:** 6-core / 12-thread AVX2 CPU (e.g. AMD Ryzen 5 3600 / 3600X or Intel Core i5-10400). 6-thread / 8-thread AVX2 CPUs (i5-9400 / Ryzen 3 3100) are supported at 720p with lower frame rates.
- **RAM:** 16 GB
- **GPU:** DirectX 12 GPU with 8 GB+ VRAM (NVIDIA RTX 2060 / AMD RX 5700 / Intel Arc A580)
- **Storage:** SATA3 SSD (mechanical HDD works, but adds multi-minute cold loads and streaming stalls)

### Recommended (20 - 30+ Raw FPS / Smooth Streaming)
- **OS:** Windows 10 / 11 (64-bit)
- **CPU:** High-IPC AVX2 CPU (AMD Ryzen 5 5600X / Ryzen 7 7800X3D or Intel Core i5-12600K / Core i7-12700KF+)
- **RAM:** Preferably 32 GB
- **GPU:** 10 - 16 GB VRAM DirectX 12 GPU (NVIDIA RTX 3080 / RTX 4070 / AMD RX 6800 XT / RX 9070 XT)
- **Storage:** NVMe SSD (PCIe 3.0 / 4.0)

*Note: Optional Frame Generation (DLSS FG / FSR 3 FG) can roughly double perceived smoothness on top of raw frame rate, though input latency still tracks the underlying raw fps.*

---

## Benchmarks

Measured in-game gameplay and loading behavior across user and community hardware configurations:

<details open>
<summary><strong>v1.0.5 Benchmarks (Rebased Runtime + Agility SDK 1.620.2.0)</strong></summary>

| System Specs (CPU · GPU · RAM · Storage) | Preset | Resolution & Upscaler | Frame Gen | Measured FPS | Notes |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series X | 1080p · DLSS | **2x Frame Gen** | **28 - 30+ fps** | Sustained playable open-world framerate; warm boot to Main Menu in ~64s (120s cold); HDD initial story load still exceeds 5 min without SSD + pre-warmed PSOs |
| **Core i5-11400F · RTX 3060 12 GB · 16 GB · HDD** | Standard | 720p / 1080p · Upscaled | **OFF** | **~30 fps (cap)** | Near 30 fps frame-limited almost all the time; periodic streaming stutters and slow cutscene/world transitions caused by mechanical HDD reads |

</details>

<details>
<summary><strong>v1.0.4 Benchmarks Archive (6C/12T CPU-Bound Microbenchmark & HDD Baseline)</strong></summary>

| System Specs (CPU · GPU · RAM · Storage) | Preset | Resolution & Upscaler | Frame Gen | Outdoor Raw FPS | Interior Raw FPS | CPU Prep / Frame | Notes |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series S | 1280x720 · DLSS Performance | **OFF** | **13.9 - 14.7 fps** (+26% to +39% vs baseline) | **10.3 - 10.9 fps** | **48.5 - 53.9 ms** (-40%) | Pre-warmed PSO open-world HDD boot measured at ~6m 57s (417s); GPU wait near 0 ms (~88% busy) |
| **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series X | 1080p · DLSS Quality | **OFF** | Similar CPU-bound scaling | -- | -- | Memory copy time reduced 48% (46.7 ms -> 24.1 ms); `thin` translation down 38% (385.5 ms -> 240.5 ms) |

</details>

**Notes:**
- Enabling **2x Frame Generation** raises **Ryzen 5 3600X + RTX 3080** gameplay from ~14 raw fps to **28 - 30+ fps** consistently.
- On **Core i5-11400F + RTX 3060 12 GB + 16 GB RAM (HDD)**, gameplay reaches near **+/-30 fps** without Frame Generation thanks to higher single-thread IPC, with remaining hitches coming from mechanical HDD streaming during open-world traversal and cutscene loading.
- DirectStorage sequential scan & bounded I/O (`LARP_DSTORAGE_HDD_MODE=1`) reduces HDD seek thrashing, but an **NVMe / SATA SSD** paired with upfront shader + PSO warm-up remains strongly recommended for fast (< 5 min) open-world loading and stutter-free cutscenes.

---

## What's Changed

- **Rebased Core Runtime (`v1.0.5`):** Updated runtime base with Agility SDK `1.620.2.0`, improved frame generation (`DLSS FG` / `FSR 3`) stability, live `F1` Settings menu, `F2` Mod Menu (`LARP_TRAINER`), and `F3` Corner Performance & VRAM HUD with adaptive DPI scaling.
- **Modular Console-Style Launcher (`v1.0.5`):** Rebuilt `MiamiVice.exe` UI with console-style panels (`Graphics & Display`, `Performance`, `Controls`, `Mod Manager`), interactive spotlight first-launch tour, DualSense/Xbox live controller detection + click-to-map button binding, 6-context Tap/Hold keyboard & mouse mapping, glowing zero-box Save Editor status icons, automatic SSD Cache/Save routing, and Smart Auto-Optimize.
- **AVX2 & Storage Optimizations:** AVX2 burst memory paths, `x86-64-v3` fat-LTO `dist` profile, DirectStorage HDD sequential scan mode, and isolated NVIDIA (`Wave32`) / AMD (`Wave64`) shader & pipeline caches.

---

## Credits

MiamiVice builds on the work of these open-source projects:

- **[Marvisak/VIctory](https://github.com/Marvisak/VIctory)** -- original D3D12.X runtime, loader, HLE, and shader translator
- **[gamingwithhomie/larp](https://github.com/gamingwithhomie/larp)** -- rebased compatibility layer runtime, shader replacements, frame generation, and overlay foundation

---

## License

Licensed under the **GNU General Public License v3.0 or later** -- see [LICENSE](LICENSE). Asset policy is enforced via `cargo xtask policy` (see [docs/asset-policy.md](docs/asset-policy.md)).
