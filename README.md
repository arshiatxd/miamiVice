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
| **Shaders & PSOs** | Built-in DXIL shader compiler + D3D12 PSO warm-up with isolated NVIDIA (`Wave32`) and AMD (`Wave64`) caches; `MIVC_HOLD_PIPELINES=0` skips startup hold while background-warming used & one-shot bake pipelines with zero dropped character/skin bakes |
| **Upscaling & FG** | NVIDIA DLSS Super Resolution, AMD FSR, and DLSS / FSR 3 / MVFG Frame Generation (`2x` to `8x`) via official local SDK installers |
| **Controls** | Auto-detects DualSense (PS5), DualShock 4 (PS4), Xbox Series, Xbox 360, or Keyboard & Mouse; dual Primary/Secondary Press, Tap & Hold keybinds |
| **Save Editor** | Live `ASAV` / `JSAV` inspection and editing (cash, Criminal Status, Love Meter, outfits, clock, player stats) with automatic slot backups |

---

## Quick Start

1. **Install or extract MiamiVice** from the [Releases](https://github.com/arshiatxd/miamiVice/releases) page (`MiamiVice-Setup-v1.0.6.exe` or `MiamiVice-v1.0.6-win64.zip`) into a local folder, preferably on an SSD. Both packages include `MiamiViceUninstall.exe` in the install folder (and Windows Installed Apps) with checkboxes to selectively keep or delete caches and saves when uninstalling.
2. **Launch `MiamiVice.exe`**: On first launch, an interactive product tour highlights where every essential setting lives.
3. **Select your game folder**: Open **Game & Paths** -> **Auto-Detect** (or **Browse**) and pick your local `game_scarlett_master.exe` folder. Cache and Save folders automatically route to your fastest SSD unless customized.
4. *(Optional)* **Install Upscaler SDKs**: In **Performance** -> **Upscaler SDKs**, click **NVIDIA DLSS** or **AMD FSR** to download official binaries locally (`Get-NVIDIA-DLSS.cmd` / `Get-AMD-FSR.cmd`).
5. **Compile & Preload Shaders/PSOs**: In **Performance**, run **Compile Shaders Only** (offline DXIL translation only) or **Compile All + Warm** (translates shaders and auto-preloads D3D12 PSOs by briefly opening and auto-closing the game window). Active tasks support true process **Pause / Play Resume / Cancel** at any point.
6. **Optimize Graphics & Display**: Open **Graphics & Display** and click **Auto-Optimize** -- MiamiVice inspects your GPU tier, VRAM, CPU thread count/AVX2 support, display modes, and drive type to tune resolution, upscaler, Frame Gen, shadows, population density, CPU draw-call boost, and DirectStorage I/O while updating live **Video Memory**, **CPU Load**, and **GPU Load** meters.
7. **Play & In-Game Overlays**: Click **Play** (or **Save & Apply** / sidebar floppy-disc **Save All** first). In-game hotkeys: `F1`/`F10` launcher-styled Settings menu (`Display`, `Upscaling & FG`, `Frames`, `Controls`, `HUD`, `Memory`, `Mods`), `F2` Mod Menu (toggle in **Others**), `F3`/`F9` MangoHud-style compact & detailed resource monitor with green frametime graph, `F7` First-Person camera, and `F8` Vehicle Camera Auto-Center. The game window displays `Americas | MiamiVice` with live FPS and frame time telemetry.

<details>
<summary>Building from source (Rust / MSVC)</summary>

Requires Windows 10/11 (64-bit), MSVC Build Tools, and the Rust toolchain in `rust-toolchain.toml`.

```powershell
# Runtime binary
cargo build --profile dist -p mivc --bin victory -j 4
copy target\dist\victory.exe .\victory.exe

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
| `MIVC_HOLD_PIPELINES` | `1` (default) / `0` | `0` skips startup pipeline holding while background-warming previously used and one-shot bake pipelines and still waiting on cached on-disk blobs. |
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

---

## Hardware Requirements

- **Minimum (~10 - 15 raw fps):** Windows 10/11 64-bit, 6C/12T AVX2 CPU (Ryzen 5 3600 / Core i5-10400), 16 GB RAM, 8 GB DX12 GPU (RTX 2060 / RX 5700), SATA SSD (HDD works with longer loads).
- **Recommended (20 - 30+ raw fps):** High-IPC AVX2 CPU (Ryzen 5 5600X / Ryzen 7 7800X3D / Core i5-12600K+), 32 GB RAM, 10–16 GB VRAM DX12 GPU (RTX 3080 / 4070 / RX 6800 XT / RX 9070 XT), NVMe SSD.

---

## Benchmarks & Loading Times

### Performance & Compatibility Matrix

| Version | System Specs (CPU · GPU · RAM · Storage) | Preset | Resolution & Upscaler | Frame Gen | Raw FPS | Shown FPS (FG) | CPU Prep / Frame | Stream Budget & VRAM | Notes |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`v1.0.6`** | **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series S (Auto-Optimize) | 1080p · DLSS Balanced/Quality | FSR 3 FG `2x` + Reflex | **26.5 – 28.2 fps** (open world) | **~56 fps** | **5.8 ms** | **4,606 MB** cap (`3,977 MB` title pool kept, `~5.4 GB` VRAM) | Default Auto-Optimize profile on `<= 10.5 GB` VRAM + `16 GB`/HDD; crisp NPC faces & skin, `0` dropped bakes |
| **`v1.0.6`** | **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series X | 1080p · DLSS Balanced/Quality | FSR 3 FG `2x` + Reflex | **17.9 – 23.2 fps** (cutscene entry) | **37 fps** (HUD) | **8.4 – 11.3 ms** | **4,606 MB** (`6,236 -> 4,606 MB`), `5.8 GB` VRAM (`+0.8 GB` shared) | Higher draw count (`2,482 – 3,114` draws/frame); `0` dropped draws and non-black entry |
| **`v1.0.51`** | **Core i5-11400F · RTX 3060 12 GB · 16 GB · HDD** | Standard | 720p / 1080p · Upscaled | OFF | **~30 fps (cap)** | -- | -- | Uncapped (`>= 11.5 GiB` VRAM) | Enters open-world free roam cleanly; `v1.0.6` further hardens one-shot NPC face/skin bakes |
| **`v1.0.4`** | **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series S | 720p · DLSS Performance | OFF | **13.9 – 14.7 fps** outdoor / **10.3 – 10.9 fps** interior | -- | **48.5 – 53.9 ms** (-40%) | `3,094 MB` pre-fix cliff | `thin` translation `-38%` (`385.5 -> 240.5 ms`), `memcpy -48%`; GPU wait near `0 ms` |

### Storage Streaming & Loading Times

| Load Stage | Pre-Fix HDD Baseline (`v1.0.4`/`v1.0.5`) | `v1.0.6` Tuned Mechanical HDD (`F:`) | SSD Cache / NVMe Notes |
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

## What's Changed (v1.0.6)

- **Zero Dropped One-Shot Character/Face Bakes & Non-Black Fast Entry (`mivc-gpu`):** Separated true one-shot `BAKE_PIXEL_SHADERS` character/skin/decoration/LUT passes from repeating compute dispatches so compute work can never exhaust `LASTING_BANK` or permanently drop a face/skin bake. Updated `MIVC_HOLD_PIPELINES=0` to wait on one-shot bakes and on-disk cached graphics blobs while background-warming `drawn-pipelines.txt`, `dispatched-pipelines.txt`, and `BAKE_PIXEL_SHADERS`, eliminating black cutscene entry frames and blank/black NPC skins.
- **Smooth 8–12 GB VRAM Stream Budgeting & Reduced Mip Thrashing (`mivc-gpu`):** Replaced the hard `< 10 GiB -> budget / 3` cliff in `auto_stream_budget()` with a headroom-proportional curve (`4,606 MB` on 10 GB GPUs, uncapped `>= 11.5 GiB`) and raised `kept_limit()` to `target / 14` (`192–768 MiB`).
- **Sub-2-Minute Warm Mechanical HDD Boot-to-3D (`mivc-hle` DirectStorage & `mivc-gpu`):** Added status-barrier-safe `(source, offset)` elevator sorting, urgent priority queueing (`HDD_URGENT_STREAK_MAX = 6`), parallel SATA NCQ depth (`MIVC_DSTORAGE_HDD_CONCURRENCY=4`), durable SSD decode store prioritizing small hot-seek reads (`MIVC_DSTORAGE_HDD_CACHE_MB=2048`), and boot-time DirectStorage prefetching, cutting warm HDD boot-to-3D times from `8m 36s` down to `63.4s – 95.4s` (`191.2s` cold).
- **Launcher-Matched In-Game Settings & MangoHud Performance Overlays (`F1`/`F10`, `F3`/`F9`):** Redesigned the `F1`/`F10` settings menu with zero-overlap HUD placement, launcher palette/pills/toggles, and `F3`/`F9` MangoHud-style compact & detailed telemetry cards with live CPU %, GPU °C, VRAM, RAM, and green frametime line graph while keeping `0` per-frame overhead when hidden.
- **`MiamiVice.exe` Launcher, In-App Updater & `MiamiViceUninstall.exe` (`v1.0.6`):** Synced `MIVC_DSTORAGE_HDD_CONCURRENCY=4` and `MIVC_DSTORAGE_HDD_CACHE_MB=2048` into `build_launch_env()`, raised the forced `MIVC_KEPT_MIPS_MB=256` cap threshold to `<= 8,500 MB` VRAM, tuned `Auto-Optimize` for `Xbox Series S` on `<= 10.5 GB` VRAM + `16 GB` RAM / HDD configs, ensured in-app `.zip`/`Setup.exe` updates always target the active install directory without double-nesting `\MiamiVice`, and added GUI `MiamiViceUninstall.exe` beside `MiamiVice.exe` with optional checkboxes to preserve or remove shader/PSO caches, DirectStorage cache, logs, and save data.

<details>
<summary>Previous Release: v1.0.51 Summary</summary>

- Integrated `#939` placed-view SRV/UAV rebuild, `#1256`/`#889` memory reaping, `#1162` RAM floor, `#1122` budget scaling, Ada/Blackwell MFG unlocker, AVX2 shadow diffing, and `F8` auto-center toggle; fixed launcher env mappings (`LARP_FRAME_RATE=1000`, `LARP_TEXTURE_DETAIL`, `blobs*` PSO scanning, PlayStation control labels).

</details>

---

## Credits

- **[arshiatxd/miamiVice](https://github.com/arshiatxd/miamiVice)** -- MiamiVice fork, `mivc-*` runtime crate architecture, AVX2 hot-path optimizations, native desktop launcher, single-click setup installer, interactive save editor, and multi-context controls
- **[Marvisak/VIctory](https://github.com/Marvisak/VIctory)** -- original D3D12.X runtime, loader, HLE, and shader translator foundation
- **[gamingwithhomie/larp](https://github.com/gamingwithhomie/larp)** -- upstream runtime compatibility improvements, shader replacements, frame generation, and overlay enhancements
- **[arshiatxd/Drift-Lift](https://github.com/arshiatxd/Drift-Lift)** -- PlayStation and Xbox controller diagram image assets

---

## License

Licensed under the **GNU General Public License v3.0 or later** -- see [LICENSE](LICENSE). Asset compliance is enforced via `cargo xtask policy` (see [docs/asset-policy.md](docs/asset-policy.md)).
