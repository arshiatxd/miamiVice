<h1 align="center">
  <br>
  <img src="assets/logo.png" alt="MiamiVice" width="380" />
  <br>
</h1>

<h4 align="center">An optimized Xbox Series compatibility layer and native desktop launcher for Windows, built from your own files.</h4>

<p align="center">
  <a href="#status">Status</a> |
  <a href="#quick-start">Quick Start</a> |
  <a href="#the-launcher">Launcher</a> |
  <a href="#runtime-variables">Env Vars</a> |
  <a href="#hardware-requirements">Requirements</a> |
  <a href="#benchmarks--loading-times">Benchmarks</a> |
  <a href="#credits">Credits</a> |
  <a href="#license">License</a>
</p>

MiamiVice is an AVX2-optimized Windows / DirectX 12 compatibility runtime (`mivc-*`) paired with a native desktop launcher (`MiamiVice.exe`) featuring auto-tuned graphics presets, shader and PSO cache compilation, multi-context controller/keyboard remapping, and live save editing. Legacy `LARP_*` and `VICTORY_*` environment variables remain supported for configuration compatibility.

> [!IMPORTANT]
> **This repository contains no game files, keys, shaders, or executables.** You must supply your own legally obtained copy readable on disk. Nothing here decrypts DRM or connects to online services; all translated shaders, pipeline caches, and saves remain local on your PC.

---

## Status

Playable in the open world on Windows 10/11 (64-bit) with DirectX 12. Performance is primarily **CPU-bound** on command-list translation and memory synchronization, scaling strongly with single-thread CPU IPC and SSD/NVMe I/O speed.

| Area | Current State |
| :--- | :--- |
| **Frame Rate** | **26.5 - 28.2 raw fps** (**~56 fps** shown with FSR 3 FG 2x) at 1080p DLSS Quality in open-world free roam on 6C/12T Zen 2 (RTX 3080 10 GB); higher-IPC CPUs (Alder Lake / Zen 3+) reach **30+ fps** raw |
| **Shaders & PSOs** | Built-in DXIL shader compiler + D3D12 PSO warm-up with isolated NVIDIA (`Wave32`) and AMD (`Wave64`) caches; default startup hold (`MIVC_HOLD_PIPELINES=1`) pre-warms only previously used & bake pipelines when history exists, while `MIVC_HOLD_PIPELINES=0` skips startup hold with inline graphics loading |
| **Upscaling & FG** | NVIDIA DLSS Super Resolution, AMD FSR, and DLSS / FSR 3 / MVFG Frame Generation (`2x` to `8x`) via official local SDK installers |
| **Controls** | Auto-detects DualSense (PS5), DualShock 4 (PS4), Xbox Series, Xbox 360, or Keyboard & Mouse; dual Primary/Secondary Press, Tap & Hold keybinds |
| **Save Editor** | Live `ASAV` / `JSAV` inspection and editing (cash, Criminal Status, Love Meter, outfits, clock, player stats) with automatic slot backups |

---

## Quick Start

1. **Install or extract MiamiVice** from the [Releases](https://github.com/arshiatxd/miamiVice/releases) page (`MiamiVice-Setup-v1.1.1.exe` or `MiamiVice-v1.1.1-win64.zip`) into a local folder, preferably on an SSD. Both packages include `MiamiViceUninstall.exe` in the install folder (and Windows Installed Apps) with checkboxes to selectively keep or delete caches and saves when uninstalling.
2. **Launch `MiamiVice.exe`**: On first launch, an interactive product tour highlights where every essential setting lives.
3. **Select your game folder**: Click **Play** (which opens a folder picker automatically if no game path is set yet) or open **Game & Paths** -> **Select Game Folder (Auto-Detect)** and pick your local `game_scarlett_master.exe` folder. Cache and Save folders automatically route to your fastest SSD unless customized.
4. *(Optional)* **Install Upscaler SDKs**: In **Performance** -> **Upscaler SDKs**, click **NVIDIA DLSS** or **AMD FSR** to download official binaries locally (`Get-NVIDIA-DLSS.cmd` / `Get-AMD-FSR.cmd`).
5. *(Recommended on NVIDIA GPUs)* **Raise the NVIDIA Shader Heap to `2048 MiB`**: NVIDIA drivers default each executable's shader heap to `512 MiB`, which can cause `0x887A0005` Device Lost crashes or sluggish PSO loading (especially on fresh installs or after upgrading from `victory.exe` to `MiamiViceRuntime.exe` without Administrator privileges). Apply it once in either of two ways:
   - **Administrator PowerShell (fastest):** Open PowerShell as Administrator, `cd` to your install folder (by default `%LOCALAPPDATA%\MiamiVice`), and run:
     ```powershell
     .\MiamiViceRuntime.exe nv-profile --mb 2048
     ```
     Verify with `.\MiamiViceRuntime.exe nv-profile` (it should report `shader heap 2048 MiB`).
   - **In-game menu (`F1` / `F10`):** Open **Memory & Driver Heap** and select `2048 MiB` (triggers the Windows UAC admin prompt automatically), then restart the game once.
6. **Compile & Preload Shaders/PSOs**: In **Performance**, run **Compile Shaders Only** (offline DXIL translation only) or **Compile All + Warm** (translates shaders and auto-preloads D3D12 PSOs by briefly opening and auto-closing the game window). Active tasks support true process **Pause / Play Resume / Cancel** at any point.
7. **Optimize Graphics & Display**: Open **Graphics & Display** and click **Auto-Optimize** -- MiamiVice inspects your GPU tier, VRAM, CPU thread count/AVX2 support, display modes, and drive type to tune resolution, upscaler, Frame Gen, shadows, population density, CPU draw-call boost, and DirectStorage I/O while updating live **Video Memory**, **CPU Load**, and **GPU Load** meters.
8. **Play & In-Game Overlays**: Click **Play** (or **Save & Apply** / sidebar floppy-disc **Save All** first). In-game hotkeys: `F1`/`F10` launcher-styled Settings menu (`Display`, `Upscaling & FG`, `Frames`, `Controls`, `HUD`, `Memory`, `Mods`), `F2` Mod Menu (toggle in **Others**), `F3`/`F9` MangoHud-style compact & detailed resource monitor with green frametime graph, `F7` First-Person camera, and `F8` Vehicle Camera Auto-Center. The game window displays `Americas | MiamiVice` with live FPS and frame time telemetry.

<details>
<summary>Building from source (Rust / MSVC)</summary>

Requires Windows 10/11 (64-bit), MSVC Build Tools, and the Rust toolchain in `rust-toolchain.toml`.

```powershell
# Runtime binary
cargo build --profile dist -p mivc --bin MiamiViceRuntime -j 4
copy target\dist\MiamiViceRuntime.exe .\MiamiViceRuntime.exe

# Launcher & Uninstaller binaries (builds MiamiVice.exe, MiamiViceUninstall.exe, MiamiViceSetup.exe)
cargo build --release --manifest-path launcher\Cargo.toml
copy launcher\target\release\MiamiVice.exe .\MiamiVice.exe
copy launcher\target\release\MiamiViceUninstall.exe .\MiamiViceUninstall.exe
```

</details>

---

## The Launcher

- **Graphics & Display:** Console-inspired UI with live value-specific descriptions, monitor-supported resolutions (480p through 4K), Title Native lockouts, Frame Gen compatibility notices (`2x`–`8x`), CPU-bound world density controls, and live RDR2/GTA V-style **Video Memory** (`<75%` Blue / `75-80%` Yellow / `>80%` Red), **CPU Load**, and **GPU Load** meters.
- **Performance:** Unified Shader & PSO Compiler dashboard with `Compile All + Warm` auto-preload (notes when opening the game briefly to build PSOs), true process-tree **Pause / Play Resume / Cancel**, NVIDIA/AMD cache routing, **Skip Startup Pipeline Hold** toggle (`MIVC_HOLD_PIPELINES=0`), and Upscaler SDK installers.
- **Controls & Keybinds:** Auto-detects connected PlayStation (`PS5 DualSense`, `PS4 DualShock 4`), `Xbox Series / One`, `Xbox 360`, or `Keyboard & Mouse` input, renders interactive click-to-map controller diagrams with centered analog thumbsticks and hardware icon glyphs, and supports Primary + Secondary inputs with `Press` / `Tap` / `Hold` triggers across 6 gameplay contexts.
- **Save Manager, Mods & Utilities:** Automatic `.bak` backups, glowing Criminal Status (`Professional` .. `Irredeemable`) & Love Meter (`Running on Empty` .. `Hot Together`) editors, `F2` Mod Menu toggle, collapsible header tab bar, floppy-disc Save All button, and resizable runtime logs.

---

## Runtime Variables

All runtime variables accept `MIVC_*` (primary), `MIAMIVICE_*`, `LARP_*`, and `VICTORY_*` prefixes so older configs remain compatible:

| Variable | Values | Effect |
| :--- | :--- | :--- |
| `MIVC_HOLD_PIPELINES` | `1` (default) / `0` | `1` holds startup until previously drawn, dispatched, and bake pipelines finish (recommended; prevents dropped draws at world load); `0` skips startup hold while background-warming used & bake pipelines. |
| `MIVC_AUDIO_LOCK` | `1` (launcher default) / `0` | Locks the APU audio heap in RAM to prevent Windows paging crackles/stutters. |
| `MIVC_DSTORAGE_HDD_MODE` | `1` / `0` | Enables status-safe elevator-sorted sequential DirectStorage reads and urgent texture/mip prioritization for mechanical HDDs. |
| `MIVC_DSTORAGE_HDD_CONCURRENCY` | `1`–`8` (default `4`) | Controls parallel DirectStorage reads on HDD so SATA NCQ overlaps seeks without thrashing. |
| `MIVC_DSTORAGE_HDD_CACHE_MB` | `0`–`4096` (default `2048` on HDD) | Caps small hot-seek reads (`<= 512 KiB` source / `<= 1 MiB` dest) cached in the SSD DirectStorage store (`MIVC_DSTORAGE_CACHE_GB`, default `4` GiB in HDD mode). |
| `MIVC_KEPT_MIPS_MB` | `192`–`768` (auto `target / 14`) | Caps retained mip caches in VRAM; launcher forces `256` only on `<= 8.5 GB` VRAM GPUs. |
| `MIVC_PIPELINE_CACHE_DIR` / `MIVC_PIPELINE_BLOBS` | `<path>` / `0` | Relocates pipeline cache directory or disables disk pipeline blobs (`0`). |
| `MIVC_MEMORY_ORPHANS` / `MIVC_OWNERLESS_VIEWS` | `1` / `<cap>` | Releases orphaned numbered copies and caps ownerless placed descriptor views. |
| `MIVC_FRAME_GENERATION` | `1` / `0` & `MIVC_FRAME_GENERATOR` (`dlss`/`fsr3`/`mvfg`) | Enables HUD-isolated Frame Generation and multiplier (`2`–`8`). |
| `MIVC_UPSCALER` / `MIVC_UPSCALER_SCALE` | `dlss`/`fsr`/`none`, `0.50`–`1.0` | Selects host super-resolution backend and internal scale. |
| `MIVC_TRAINER` / `MIVC_MOD_MENU` | `1` / `0` | Enables the `F2` in-game Mod Menu overlay. |
| `MIVC_COMPILER_GUARD` | `1` (default on AMD) / `0` | Catches a fault in the driver's shader compiler while a pipeline is made, logs it and refuses that pipeline instead of ending the game. `MIVC_LOG_PIPELINE_COMPILE` names each pipeline before its compile. |
| `MIVC_ANTILAG2` | `1` / `0` (default) | AMD Radeon Anti-Lag 2 on AMD drivers; turned off by itself while frame generation runs. |
| `MIVC_FSR_FG_PROXY` | `1` / `0` (default) | FSR frame generation through AMD's own frame-generation swap chain, which generates and paces the frames. `MIVC_FSR_SWAPCHAIN_VERSION` / `MIVC_FSR_FG_VERSION` pin its versions (3.1 by default under it). |
| `MIVC_FSR_VERSION` / `MIVC_FSR_FG_VERSION` | `3`, `3.1`, `4.0`, `3.1.4` ... | Pins the FSR upscaler / frame-generation version the AMD runtime offers; an unknown version keeps the runtime's pick. |
| `MIVC_ROOT_CONSTANTS_FIRST` / `MIVC_ROOT_DENY_UNUSED` | `1` (default on AMD) / `0` | AMD root-signature layout: per-draw constants first and unused stages denied. `0` turns each off for an A/B. |
| `MIVC_BVH_FENCES` | `1` (default on AMD) / `0` | Memory fence before the ray-tracing structure builder's atomics. |
| `MIVC_HEAP_FIRST_LANE` / `MIVC_QUAD_LIVE` / `MIVC_HEAP_NONUNIFORM` / `MIVC_NO_LIVE_QUADS` | see notes | AMD shader workarounds; RX 6000 cards are recognised by device id and get the live-quad test off and one compute program's heap indices marked non-uniform by default. `0` turns each off. |
| `MIVC_DSP_GAIN` / `MIVC_DSP_CONVOLVE` | `0`–`4` (default `1`) / `0` | Scales (or with `0` silences) the computed in-world speaker audio (TVs, phone calls) against clipping or crackle. |

---

## Hardware Requirements

| Tier | CPU | RAM | GPU | Storage | Preset and expected result |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Minimum** | 6C/12T AVX2 (Ryzen 5 3600 / Core i5-10400) | 16 GB | 6–8 GB DX12 (RTX 2060 / RTX 4050 Laptop / RX 5700) | SATA SSD; an HDD works with the HDD layout and longer loads | Xbox Series S or Low, 1080p upscaled, `2048` texture cap: about 10–15 raw fps, roughly double with 2x frame generation |
| **Recommended** | Core i5-12400HX / Ryzen 5 5600X or newer | 24 GB | RTX 4050 Laptop 6 GB, RTX 3080 10 GB or similar | NVMe SSD | Xbox Series S, 1080p DLSS Quality/Balanced. Measured: RTX 4050 Laptop + i5-12400HX + 24 GB 30+ raw / 55–68 fps with 2x FG; RTX 3080 + Ryzen 5 3600X 26.5–28.2 raw / ~56 fps with 2x FG |
| **High** | Ryzen 7 7800X3D / Core i5-12600K or newer | 32 GB | 12–16 GB (RTX 4070 or above / RX 6800 XT / RX 9070 XT) | NVMe SSD | Xbox Series X, High or Ultra; ray tracing on Ultra needs 12 GB VRAM. Not yet measured for v1.1.1 |

Windows 10/11 64-bit and a DX12 GPU are required on every tier.

- **Page file:** keep a page file of at least 8–16 GB on an SSD (16 GB with 16 GB RAM). With none, the game can stop with too little memory free while textures stream.
- **Free space:** MiamiVice itself takes about 0.2 GB. Keep at least 15 GB free on the drive that holds the cache folder: below 15 GB the launcher warns, and below 6 GB the texture store stops writing. The launcher's texture store suggestion is 2 GB on an HDD, and on an SSD the largest step within half of the space above 6 GB. The HDD layout copies the streamed game data in read order to the cache drive; the launcher shows its size before it is built.
- **Low VRAM (6–8 GB):** use Xbox Series S or Low with the `2048` texture cap; leave ray tracing off.

---

## Benchmarks & Loading Times

### Performance & Compatibility Matrix

| Version | System Specs (CPU · GPU · RAM · Storage) | Preset | Resolution & Upscaler | Frame Gen | Raw FPS | Shown FPS (FG) | CPU Prep / Frame | Stream Budget & VRAM | Notes |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`v1.0.8`** | **Core i5-12400HX · RTX 4050 Laptop 6 GB · 24 GB DDR5-4800 · NVMe SSD** | Xbox Series S (Tuned) | 1080p · DLSS Quality/Balanced (`0.10` sharp) | DLSS FG `2x` + Reflex Boost (or FSR 3 FG `2x`) | **30+ fps** (free roam) | **55 – 68 fps** | -- | Fits `6 GB` VRAM (`Series S` pool + `2048` tex cap, `256 MB` DStorage staging) | Cutscenes load cleanly; `RT Off`, `Shadows/Reflections/Water Medium`, `LOD 0.75–0.85`, `Grass 0.55`, `HDD I/O Off`, `4` PSO workers, `Skip Hold Off`, `2048 MiB` NVIDIA shader heap |
| **`v1.0.6`** | **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series S (Auto-Optimize) | 1080p · DLSS Balanced/Quality | FSR 3 FG `2x` + Reflex | **26.5 – 28.2 fps** (open world) | **~56 fps** | **5.8 ms** | **4,606 MB** cap (`3,977 MB` title pool kept, `~5.4 GB` VRAM) | Default Auto-Optimize profile on `<= 10.5 GB` VRAM + `16 GB`/HDD; crisp NPC faces & skin, `0` dropped bakes |
| **`v1.0.6`** | **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series X | 1080p · DLSS Balanced/Quality | FSR 3 FG `2x` + Reflex | **17.9 – 23.2 fps** (cutscene entry) | **37 fps** (HUD) | **8.4 – 11.3 ms** | **4,606 MB** (`6,236 -> 4,606 MB`), `5.8 GB` VRAM (`+0.8 GB` shared) | Higher draw count (`2,482 – 3,114` draws/frame); `0` dropped draws and non-black entry |
| **`v1.0.51`** | **Core i5-11400F · RTX 3060 12 GB · 16 GB · HDD** | Standard | 720p / 1080p · Upscaled | OFF | **~30 fps (cap)** | -- | -- | Uncapped (`>= 11.5 GiB` VRAM) | Enters open-world free roam cleanly; `v1.0.6` further hardens one-shot NPC face/skin bakes |
| **`v1.0.4`** | **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series S | 720p · DLSS Performance | OFF | **13.9 – 14.7 fps** outdoor / **10.3 – 10.9 fps** interior | -- | **48.5 – 53.9 ms** (-40%) | `3,094 MB` pre-fix cliff | `thin` translation `-38%` (`385.5 -> 240.5 ms`), `memcpy -48%`; GPU wait near `0 ms` |

<details>
<summary>6 GB VRAM Laptop + NVMe Tuned Settings Profile (i5-12400HX · RTX 4050 Laptop · 24 GB DDR5-4800)</summary>

Achieves **30+ raw fps**, **55–68 fps** in open-world free roam with 2x Frame Generation, and clean cutscene loading while staying inside 6 GB VRAM:

- **Display & Frame Generation:** `Borderless` (`Allow Tearing: On`), `1920x1080`, `Frame Lock: 60 FPS` (or `Unlimited` on 120/144 Hz panels), `NVIDIA DLSS` (`Quality` or `Balanced`, `Sharpening: 0.10`), `NVIDIA DLSS FG` (`2x`, via `Get-NVIDIA-DLSS.cmd`, or `FSR 3`), `HUD-less FG: On`, `Reflex: Boost` (pauses automatically if using FSR FG).
- **Graphics:** `Console Mode: Xbox Series S`, `Ray Tracing: Off`, `Ambient Light / Ambient Specular / Early Depth / Shader Replacements: On`, `Shadow / Reflection / Water Quality: Medium`, `CPU Draw-Call Boost: Off`, `LOD Scale: 0.75–0.85`, `Grass LOD: 0.55`, `Small Cull Threshold: 1.25–1.75`, `Texture Max Dimension: 2048`, `Anisotropic Filtering: 8x–16x`.
- **Streaming & Storage:** `HDD Sequential I/O Reader: Off` (full NVMe queue depth), `DirectStorage Staging: 256 MB`, `Texture Stage Budget: 16 ms`, `Bounded Texture Catch-Up: Off`, `Disk Texture Store: On`, `Pipeline Binary Library: On`, `Active GPU Cache Route: Auto-Detect`, `PSO Background Workers: 4`, `Skip Startup Pipeline Hold: Off`.
- **One-Time NVIDIA Setup:** Install DLSS DLLs (`Get-NVIDIA-DLSS.cmd`) and set the NVIDIA shader heap to `2048 MiB` (`MiamiViceRuntime.exe nv-profile --mb 2048` from Administrator PowerShell, or via the in-game `F1`/`F10` **Memory & Driver Heap** menu).

</details>

### Storage Streaming & Loading Times

| Load Stage | Pre-Fix HDD Baseline (`v1.0.4`/`v1.0.5`) | `v1.0.7` Tuned Mechanical HDD (`F:`) | SSD Cache / NVMe Notes |
| :--- | :--- | :--- | :--- |
| **Boot to Main Menu** | `64s` warm / `~120s` cold | **~32s warm** | `MIVC_HOLD_PIPELINES=0` enters menu quickly while background-warming used & bake pipelines |
| **Boot to 3D Entry (Warm / Cold HDD)** | **8m 36s (`515.9s`)** (`~6m 57s` warmed) | **63.4s – 95.4s warm** / **191.2s cold** | Driven by `MIVC_DSTORAGE_HDD_CONCURRENCY=4`, status-safe elevator sorting, urgent mip priority, small-read cache prioritization, and pre-entry DirectStorage prefetch |
| **Cutscene Entry Frame** | Black frames / `1,000+` dropped draws (`MIVC_HOLD_PIPELINES=0`) | **Non-black immediate 3D entry (`0` dropped draws)** | Waits cleanly on `BAKE_PIXEL_SHADERS` & on-disk cached graphics blobs while feeding watchdog |

### `v1.0.6` Diagnostics & Memory Audit (`RTX 3080 10 GB` Open-World Telemetry)

| Telemetry Metric | Pre-Fix Value | `v1.0.6` Measured Value | Outcome |
| :--- | :--- | :--- | :--- |
| **Auto Stream Pool Budget (`pager.rs`)** | `3,094 MB` (`< 10 GiB` hard cliff) | **`4,606 MB`** (`+48.9%` headroom) | Fits `Xbox Series S` `3,977 MB` title pool with zero lowering |
| **Starved / Pressure Frames (`StarvedFrames`)** | Frequent mip thrashing | **`0` of `11` sampled windows (`0` `LowerCalls`)** | Eliminates low-res mip cycling during camera pans |
| **Kept Mips Cache (`kept_limit`)** | `128 – 512 MiB` (`target / 24`, capped `256 MB`) | **`192 – 768 MiB` (`target / 14`, `614 – 649 MB` active)** | **`0` `KEPT_DROPPED` evictions** across `9,557 – 9,981` kept textures |
| **One-Shot Character / Face Bakes (`make.rs`)** | Dropped under compute queue pressure | **`0` dropped bake draws** | Full skin, hair, face, and cloth shading on NPCs and protagonists |
| **Descriptor View Heap Peak (`DEVICE_WRITES`)** | Warning at `end=606,782` | **Peak slot `341,413 <= 606,782` (`0` past `end`)** | Preserves all `83,257` cached DXIL shader blobs cleanly |
| **DirectStorage SSD Store Hit Rate** | `~21%` uncached small seeks | **`4,786` boot hits (`7.9s`) / `~51%` open-world hits** | Bounded `2 GiB` small-read cache (`<= 512 KiB` src / `<= 1 MiB` dst) |

---

## What's Changed (v1.1.1)

- **AMD Radeon support pass (from larp-amd):** a driver shader-compiler fault while a pipeline is made is caught and the pipeline refused instead of the game ending (`MIVC_COMPILER_GUARD`); AMD cards are named by PCI device id (RDNA 1 to 4) with the driver version in the start line, an RX 9000 mesh program that loses the device is left out by default, and RX 7000/9000 cards with a driver older than tested get a warning; AMD root signatures put per-draw constants first and deny unused stages; the ray-tracing structure builder's atomics are fenced; heap indices are read once for the wave on AMD, RX 6000 cards get the live-quad test off and one compute program (the first-cutscene and damage-effect crash) marked non-uniform; two more pixel programs join the default safer-form list after device removals on RX 7000 and RX 9000; the shadow-ray replacements trace a light's slot only when it shows a ray-tracing structure (the RDNA 2 world-entry crash).
- **FSR frame generation on AMD:** optional AMD frame-generation swap chain (`MIVC_FSR_FG_PROXY=1`), sized to the composited back buffer and generating in the scene's rectangle (no black frames when the scene is scaled into a larger buffer), FSR 3.1 by default under it, and version pins for the upscaler and frame generation (`MIVC_FSR_VERSION`, `MIVC_FSR_FG_VERSION`).
- **AMD Radeon Anti-Lag 2** (`MIVC_ANTILAG2=1`, off by default), paced at the start of each game tick and turned off while frames are generated.
- **Audio:** in-world speaker convolution gain and off switch (`MIVC_DSP_GAIN`, `MIVC_DSP_CONVOLVE=0`) against crackling or clipping TVs and phone calls; spatial audio falls back to a working endpoint when the virtual one fails.
- **NVIDIA and general:** NVIDIA user-data rows zeroed where the driver cannot know them; fence waits through `WaitOnAddress` (`MIVC_OPT_FENCE_WAIT`); an AMD pipeline-worker cap of 8; the shader cache key now includes every translator switch that changes output, so a changed switch never serves stale translations.
- **How to use:** every switch above is off or at the tested default unless listed as on by default; set it in the launcher's advanced options or as an environment variable (see Runtime Variables). Each `0` value turns a default-on workaround off for comparison.

## What's Changed (v1.1.0)

- **6 GB VRAM Stream Pool & Keylento Deadlock Fix (`pager.rs`, `mips.rs`, `config.rs`, `runner.rs`):** Raised the 6 GB VRAM `auto_stream_budget()` floor from `1,717 MiB` to `2,240 MiB`, added a bounded `512 MiB` emergency streaming-pause loan paired with immediate lock-free kept-mip trimming to prevent `0x80000003` pressure deadlocks (`card_room_mb == 0`), switched launcher Auto-Optimize on 6 GB + >=16 GB RAM PCs to keep Xbox Series S `1080p` / `2048` textures (`MIVC_KEPT_MIPS_MB=192`) instead of downgrading to `1024`, and recovered cleanly from stale `.tmp-*` shader/pipeline cache files (`#2161`). *(Note: a clean full shader compile contains ~27k files — `25,753` precompiled DXIL entries plus ~1–2k runtime shaders; 50k+ folder counts come from prior-build hashes retained across updates.)*
- **Upstream Runtime & GPU Stability Ports:** Ported `FenceRef` COM lifetime retention across deferred waits/signals (`#3033`), hybrid-laptop high-performance DXGI adapter matching and Streamline projection validation/history resets (`#655`, `#590`), tile unmap copy-queue ordering (`#2378`), view-heap null sampler fallback and quiet 0-element buffer views (`#3196`, `#2493`), copyback seqlock Acquire/Release ordering (`#1774`), enhanced barrier normalization (`#2389`), BVH packed index block scans past 4096 (`#2282`), draw rect scratch overflow guard (`#2251`), pipeline saturating buffer offset (`#3245`), 48-bit DRED fault sign extension (`#2484`), quoted env path trimming (`#2743`), startup NVIDIA heap advisory log (`#2988`), replay snapshot TLS null checks (`#2274`), and pager refusal INFO diagnostics.
- **Sharp Native Textures (`manual_mip_bias` & Streaming Fix):** Restored the title's native `-1.5` texture mip LOD bias (`manual_mip_bias = default`) across all launcher presets and Auto-Optimize, replaced the `0.0..=1.5` slider with a `-2.0` to `+1.0` **Texture Mip LOD Bias** stepper (`Native (-1.5)` default), stopped forcing `decoration_resolution_shift = 1` on Medium/High shadows and `max_tex_upgrades_per_frame = 2` on non-LowMaxFps presets, and added a one-time `config_revision = 2` migration in the launcher and updater to clean up legacy blurred mip bias configs.
- **Closed-Pipe Crash Fix (`os error 232` / `0xc0000409`) & Full-Session Logging:** Replaced panicking runtime `println!` / `eprintln!` calls across gameplay and in-game settings hooks with non-panicking `mivc_core::safe_println!` / `safe_eprintln!`, redirected `MiamiViceRuntime.exe` stdout/stderr directly to `miamivice-<ts>.log` with UI tailing so closing `MiamiVice.exe` never breaks the game's stdio pipe or cuts off logs, and added lossy UTF-8 line reading for preload/SDK child processes.

<details>
<summary>Previous Releases: v1.0.8, v1.0.7, v1.0.6 & v1.0.51 Summary</summary>

- **v1.0.8:** Renamed runtime binary from `victory.exe` to `MiamiViceRuntime.exe` across the stack; fixed repeating surface light-to-dark flicker (native TAA restoration, GI/lighting protection on `cpu_draw_boost`, updated shader replacements `191ecaed66eea3b1` / `1aa247ed3653b616`); fixed startup pipeline hold queue filtering and no-hold worker starvation (`mivc-gpu`); added per-volume rotational seek-penalty detection (`mivc-hle`), upstream perf ports (`mimalloc`, `xmem`, `ownedslab`, SDL touchpad-to-VIEW), client path auto-selection, and `2048 MiB` NVIDIA shader heap checks/migration.

- **v1.0.7:** Sub-2-minute warm mechanical HDD boot-to-3D (`63.4s – 95.4s` warm / `191.2s` cold), launcher-matched `F1`/`F10` Settings & `F3`/`F9` MangoHud telemetry overlays, standalone GUI uninstaller (`MiamiViceUninstall.exe`), and in-place `.zip`/`Setup.exe` updater targeting.
- **v1.0.6:** Separated true one-shot `BAKE_PIXEL_SHADERS` passes (`0` dropped face/skin bakes, non-black fast entry with `MIVC_HOLD_PIPELINES=0`), smoothed `auto_stream_budget()` for 8–12 GB GPUs (`4,606 MB` on 10 GB), raised `kept_limit()` to `target / 14`, tuned launcher `Auto-Optimize` and `build_launch_env()` defaults, and upgraded registry-backed `--dir` updater support.
- **v1.0.51:** Integrated `#939` placed-view SRV/UAV rebuild, `#1256`/`#889` memory reaping, `#1162` RAM floor, `#1122` budget scaling, Ada/Blackwell MFG unlocker, AVX2 shadow diffing, and `F8` auto-center toggle; fixed launcher env mappings (`LARP_FRAME_RATE=1000`, `LARP_TEXTURE_DETAIL`, `blobs*` PSO scanning, PlayStation control labels).

</details>

---

## Credits

MiamiVice builds on the work of these projects:

- [arshiatxd/miamiVice](https://github.com/arshiatxd/miamiVice)
- [Marvisak/VIctory](https://github.com/Marvisak/VIctory)
- [larpcity/larp](https://github.com/larpcity/larp)
- [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp)
- [iceboerg00/larp-amd](https://github.com/iceboerg00/larp-amd)
- [lobomfz/VIctory-xmem](https://github.com/lobomfz/VIctory-xmem)
- [ToLIManl/VIctory-Hydra](https://github.com/ToLIManl/VIctory-Hydra)
- [bymsec/victory-rx580](https://github.com/bymsec/victory-rx580)
- [arshiatxd/Drift-Lift](https://github.com/arshiatxd/Drift-Lift)
- [NotHGM/save-garage](https://github.com/NotHGM/save-garage) (GPL-3.0 with the additional terms in [docs/notices/save-garage-NOTICE.txt](docs/notices/save-garage-NOTICE.txt))
- [ShyVortex/dlss-unlocked](https://github.com/ShyVortex/dlss-unlocked) (MIT): the RTX 20/30 frame generation setup
- [ItsAdeline/NVSmooth30](https://github.com/ItsAdeline/NVSmooth30) (MIT): Smooth Motion on RTX 30, installed by the user through the Mod Manager
- [sdli1995/dlssg_for_sm86](https://github.com/sdli1995/dlssg_for_sm86) (MIT): DLSS frame generation on RTX 20/30. The launcher downloads its release from GitHub on request; its NVIDIA files keep NVIDIA's terms (`THIRD_PARTY_NOTICES.txt` in `mfg\dlssg_sm86`).

The AMD Radeon Anti-Lag 2 integration came to larp-amd from eikkapine/jaxe via RedHex, and the DSP gain switch is an idea from the Gimzzy build (GPL-3.0).

Third-party mods offered in the Mod Manager keep their authors' credits and license files in their install folders.

Based on Save Garage by NotHGM (https://github.com/NotHGM/save-garage)

The Save Editor's time of day, health, armour, ammo, consumable and cheat edits (`apps/mivc/src/savetool/feat.rs`) are ported from Save Garage 1.56.0. They are a modified version made for MiamiVice, not the official Save Garage, and NotHGM does not make, check or support them. Save Garage's cheat table comes from EizoVoid's [GTA-VI-61-CheatCodes-Unlocker](https://github.com/Eizovoid/GTA-VI-61-CheatCodes-Unlocker) (GPL-3.0). To support the original: https://savegarage.dev/support

---

## License

Licensed under the **GNU General Public License v3.0 or later** -- see [LICENSE](LICENSE). Asset compliance is enforced via `cargo xtask policy` (see [docs/asset-policy.md](docs/asset-policy.md)).
