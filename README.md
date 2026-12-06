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

MiamiVice is a fork of [VIctory](https://github.com/Marvisak/VIctory) that integrates upstream compatibility improvements from [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp), renamed `mivc-*` runtime crates with `MIVC_*` / `LARP_*` / `VICTORY_*` environment compatibility, AVX2 hot-path optimizations, full keyboard/mouse + controller mapping, live save editing, and a native desktop launcher (`MiamiVice.exe`).

> [!IMPORTANT]
> **This repository contains no game files, keys, shaders, or executables.** You must supply your own legally obtained copy readable on disk. Nothing here decrypts DRM or connects to online services; all translated shaders, pipeline caches, and saves remain local on your PC.

---

## Status

Playable in the open world on Windows 10/11 (64-bit) with DirectX 12. Performance is primarily **CPU-bound** on command-list translation and memory synchronization, scaling strongly with single-thread CPU IPC and SSD/NVMe I/O speed.

| Area | Current State |
| :--- | :--- |
| **Raw Frame Rate** | **13.9 - 14.7 fps** outdoor and **10.3 - 10.9 fps** interior on 6C/12T Zen 2 (720p DLSS Performance, FG OFF); higher-IPC CPUs (Alder Lake / Zen 3+) approach **20 - 30 fps** raw |
| **Shaders & PSOs** | Built-in DXIL shader compiler + D3D12 PSO warm-up with isolated NVIDIA (`Wave32`) and AMD (`Wave64`) caches, plus optional `MIVC_HOLD_PIPELINES=0` fast menu boot |
| **Upscaling & FG** | NVIDIA DLSS Super Resolution, AMD FSR, and DLSS / FSR 3 / MVFG Frame Generation (`2x` to `8x`) via official local SDK installers |
| **Controls** | Auto-detects DualSense (PS5), DualShock 4 (PS4), Xbox Series, Xbox 360, or Keyboard & Mouse; dual Primary/Secondary Press, Tap & Hold keybinds |
| **Save Editor** | Live `ASAV` / `JSAV` inspection and editing (cash, Criminal Status, Love Meter, outfits, clock, player stats) with automatic slot backups |

---

## Quick Start

1. **Install or extract MiamiVice** from the [Releases](https://github.com/arshiatxd/miamiVice/releases) page (`MiamiVice-Setup-v1.0.5.exe` or `MiamiVice-v1.0.5-win64.zip`) into a local folder, preferably on an SSD.
2. **Launch `MiamiVice.exe`**: On first launch, an interactive product tour highlights where every essential setting lives.
3. **Select your game folder**: Open **Game & Paths** -> **Auto-Detect** (or **Browse**) and pick your local `game_scarlett_master.exe` folder. Cache and Save folders automatically route to your fastest SSD unless customized.
4. *(Optional)* **Install Upscaler SDKs**: In **Performance** -> **Upscaler SDKs**, click **NVIDIA DLSS** or **AMD FSR** to download official binaries locally (`Get-NVIDIA-DLSS.cmd` / `Get-AMD-FSR.cmd`).
5. **Compile & Preload Shaders/PSOs**: In **Performance**, run **Compile Shaders Only** (offline DXIL translation only) or **Compile All + Warm** (translates shaders and auto-preloads D3D12 PSOs by briefly opening and auto-closing the game window). Active tasks support true process **Pause / Play Resume / Cancel** at any point.
6. **Optimize Graphics & Display**: Open **Graphics & Display** and click **Auto-Optimize** -- MiamiVice inspects your GPU tier, VRAM, CPU thread count/AVX2 support, display modes, and drive type to tune resolution, upscaler, Frame Gen, shadows, population density, CPU draw-call boost, and DirectStorage I/O while updating live **Video Memory**, **CPU Load**, and **GPU Load** meters.
7. **Play & In-Game Overlays**: Click **Play** (or **Save & Apply** / sidebar floppy-disc **Save All** first). In-game hotkeys: `F1` Settings menu, `F2` Mod Menu (toggle in **Others**), `F3` Performance HUD, `F7` First-Person camera. The game window displays `Americas | MiamiVice` with live FPS and frame time telemetry.

<details>
<summary>Building from source (Rust / MSVC)</summary>

Requires Windows 10/11 (64-bit), MSVC Build Tools, and the Rust toolchain in `rust-toolchain.toml`.

```powershell
# Runtime (`dist` profile enables fat LTO, single codegen unit, and x86-64-v3 AVX2)
cargo build --profile dist -p mivc --bin victory
copy target\dist\victory.exe .\victory.exe

# Native desktop launcher
cargo build --release --bin MiamiVice --manifest-path launcher\Cargo.toml
copy launcher\target\release\MiamiVice.exe .\MiamiVice.exe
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
| `MIVC_HOLD_PIPELINES` | `1` (default) / `0` | `0` lets you enter the main menu immediately without waiting for queued host pipelines (`Skip Startup Pipeline Hold`). |
| `MIVC_AUDIO_LOCK` | `1` (launcher default) / `0` | Locks the APU audio heap in RAM to prevent Windows paging crackles/stutters. |
| `MIVC_DSTORAGE_HDD_MODE` | `1` / `0` | Forces elevator-sorted sequential DirectStorage reads for mechanical HDDs. |
| `MIVC_PIPELINE_CACHE_DIR` / `MIVC_PIPELINE_BLOBS` | `<path>` / `0` | Relocates pipeline cache directory or disables disk pipeline blobs (`0`). |
| `MIVC_MEMORY_ORPHANS` / `MIVC_OWNERLESS_VIEWS` | `1` / `<cap>` | Releases orphaned numbered copies and caps ownerless placed descriptor views. |
| `MIVC_FRAME_GENERATION` | `1` / `0` & `MIVC_FRAME_GENERATOR` (`dlss`/`fsr3`/`mvfg`) | Enables HUD-isolated Frame Generation and multiplier (`2`–`8`). |
| `MIVC_UPSCALER` / `MIVC_UPSCALER_SCALE` | `dlss`/`fsr`/`none`, `0.50`–`1.0` | Selects host super-resolution backend and internal scale. |
| `MIVC_TRAINER` / `MIVC_MOD_MENU` | `1` / `0` | Enables the `F2` in-game Mod Menu overlay. |

---

## Hardware Requirements

- **Minimum (~10 - 15 raw fps):** Windows 10/11 64-bit, 6C/12T AVX2 CPU (Ryzen 5 3600 / Core i5-10400), 16 GB RAM, 8 GB DX12 GPU (RTX 2060 / RX 5700), SATA SSD (HDD works with longer loads).
- **Recommended (20 - 30+ raw fps):** High-IPC AVX2 CPU (Ryzen 5 5600X / Ryzen 7 7800X3D / Core i5-12600K+), 32 GB RAM, 10–16 GB VRAM DX12 GPU (RTX 3080 / 4070 / RX 6800 XT / RX 9070 XT), NVMe SSD.

---

## Benchmarks & Loading Times

### Frame Rate Benchmarks

<details open>
<summary><strong>v1.0.5 Benchmarks (Rebased Runtime + Agility SDK 1.620.2.0 + mivc-*)</strong></summary>

| System Specs (CPU · GPU · RAM · Storage) | Preset | Resolution & Upscaler | Frame Gen | Measured FPS | Notes |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series X | 1080p · DLSS Quality | **2x DLSS FG** | **28 - 30+ fps** | Sustained playable open-world framerate; warm boot ~64s; HDD story load >5 min unless using SSD + warmed PSOs |
| **Core i5-11400F · RTX 3060 12 GB · 16 GB · HDD** | Standard | 720p / 1080p · Upscaled | **OFF** | **~30 fps (cap)** | Higher single-thread IPC hits near 30 fps frame cap; remaining periodic hitches stem from mechanical HDD reads |

</details>

<details>
<summary><strong>v1.0.4 Benchmarks Archive (CPU-Bound Microbenchmark & HDD Baseline)</strong></summary>

| System Specs (CPU · GPU · RAM · Storage) | Preset | Resolution & Upscaler | Frame Gen | Outdoor Raw FPS | Interior Raw FPS | CPU Prep / Frame | Notes |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series S | 1280x720 · DLSS Performance | **OFF** | **13.9 - 14.7 fps** (+26% to +39%) | **10.3 - 10.9 fps** | **48.5 - 53.9 ms** (-40%) | GPU wait near 0 ms (~88% busy); `thin` translation reduced 38% (`385.5 -> 240.5 ms`); memcpy down 48% |
| **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series X | 1080p · DLSS Quality | **OFF** | CPU-limited parity | -- | -- | Same CPU-bound frame prep ceiling with higher VRAM budget |

</details>

### Loading Screen Times (Measured on Pre-Warmed vs Cold HDD)

| Load Stage | Storage & State | Measured Time | Notes |
| :--- | :--- | :--- | :--- |
| **Boot to Main Menu** | HDD · Warm shader/PSO cache | **~64 seconds** | `~120 seconds` on cold boot; setting `Skip Startup Pipeline Hold` (`MIVC_HOLD_PIPELINES=0`) enters menu immediately |
| **Story / Open-World Load** | Mechanical HDD · Pre-warmed PSOs | **~6m 57s (417s)** | Initial open-world load on HDD still exceeds 5 min; `MIVC_DSTORAGE_HDD_MODE=1` prevents seek thrashing |
| **Cutscene & Area Streaming** | NVMe / SATA SSD vs HDD | **Under 5 min on SSD** | Moving game + cache + save folders onto an SSD removes HDD streaming stalls and blackouts |

---

## What's Changed (v1.0.5)

- **Rebased Core Runtime & `mivc-*` Workspace:** Integrated upstream compatibility updates (decoupled XMA audio decoding + `MIVC_AUDIO_LOCK` anti-crackle heap lock, targeted RT UAV barriers & async 5s sweep hitch fix, placed-view & orphan memory leak fixes, RX 9070 XT low-4 GiB startup cushion, hybrid-GPU laptop adapter selection, DLSS FG GPU-bound pacer fixes, 240Hz DSC borderless / `5120x1440` display fixes, DualSense trigger release, and RAM-scaled pipeline workers), unified under `crates/mivc-*` and `apps/mivc` with `.mivc-root`, `MIVC_*`/`LARP_*`/`VICTORY_*` env fallbacks, Agility SDK `1.620.2.0`, `MIVC_HOLD_PIPELINES=0`, `Americas | MiamiVice` window branding, and fast direct-archive shader scanning.
- **Overhauled `MiamiVice.exe` Launcher:** Interactive product tour, auto-detected Drift-Lift PS5/PS4/Xbox/360/KB&M mapper with analog thumbsticks & hardware icons, Primary/Secondary `Press`/`Tap`/`Hold` keybinds, reactive VRAM/CPU/GPU budget meters, true process Pause/Play Resume, auto-preload in `Compile All + Warm`, hardware-aware Auto-Optimize, and Save Editor icons.

---

## Credits

- **[Marvisak/VIctory](https://github.com/Marvisak/VIctory)** -- original D3D12.X runtime, loader, HLE, and shader translator
- **[gamingwithhomie/larp](https://github.com/gamingwithhomie/larp)** -- upstream compatibility runtime, shader replacements, frame generation, and overlay improvements
- **[arshiatxd/Drift-Lift](https://github.com/arshiatxd/Drift-Lift)** -- PlayStation and Xbox controller layout image assets

---

## License

Licensed under the **GNU General Public License v3.0 or later** -- see [LICENSE](LICENSE). Asset compliance is enforced via `cargo xtask policy` (see [docs/asset-policy.md](docs/asset-policy.md)).
