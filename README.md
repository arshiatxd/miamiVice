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
| **Frame Rate** | **26.5 - 28.2 raw fps** (**~56 fps** shown with FSR 3 FG 2x) at 1080p DLSS Quality in open-world free roam on 6C/12T Zen 2 (RTX 3080 10 GB); higher-IPC CPUs (Alder Lake / Zen 3+) reach **30+ fps** raw |
| **Shaders & PSOs** | Built-in DXIL shader compiler + D3D12 PSO warm-up with isolated NVIDIA (`Wave32`) and AMD (`Wave64`) caches; `MIVC_HOLD_PIPELINES=0` skips startup hold while background-warming used & one-shot bake pipelines with zero dropped character/skin bakes |
| **Upscaling & FG** | NVIDIA DLSS Super Resolution, AMD FSR, and DLSS / FSR 3 / MVFG Frame Generation (`2x` to `8x`) via official local SDK installers |
| **Controls** | Auto-detects DualSense (PS5), DualShock 4 (PS4), Xbox Series, Xbox 360, or Keyboard & Mouse; dual Primary/Secondary Press, Tap & Hold keybinds |
| **Save Editor** | Live `ASAV` / `JSAV` inspection and editing (cash, Criminal Status, Love Meter, outfits, clock, player stats) with automatic slot backups |

---

## Quick Start

1. **Install or extract MiamiVice** from the [Releases](https://github.com/arshiatxd/miamiVice/releases) page (`MiamiVice-Setup-v1.0.6.exe` or `MiamiVice-v1.0.6-win64.zip`) into a local folder, preferably on an SSD.
2. **Launch `MiamiVice.exe`**: On first launch, an interactive product tour highlights where every essential setting lives.
3. **Select your game folder**: Open **Game & Paths** -> **Auto-Detect** (or **Browse**) and pick your local `game_scarlett_master.exe` folder. Cache and Save folders automatically route to your fastest SSD unless customized.
4. *(Optional)* **Install Upscaler SDKs**: In **Performance** -> **Upscaler SDKs**, click **NVIDIA DLSS** or **AMD FSR** to download official binaries locally (`Get-NVIDIA-DLSS.cmd` / `Get-AMD-FSR.cmd`).
5. **Compile & Preload Shaders/PSOs**: In **Performance**, run **Compile Shaders Only** (offline DXIL translation only) or **Compile All + Warm** (translates shaders and auto-preloads D3D12 PSOs by briefly opening and auto-closing the game window). Active tasks support true process **Pause / Play Resume / Cancel** at any point.
6. **Optimize Graphics & Display**: Open **Graphics & Display** and click **Auto-Optimize** -- MiamiVice inspects your GPU tier, VRAM, CPU thread count/AVX2 support, display modes, and drive type to tune resolution, upscaler, Frame Gen, shadows, population density, CPU draw-call boost, and DirectStorage I/O while updating live **Video Memory**, **CPU Load**, and **GPU Load** meters.
7. **Play & In-Game Overlays**: Click **Play** (or **Save & Apply** / sidebar floppy-disc **Save All** first). In-game hotkeys: `F1` Settings menu, `F2` Mod Menu (toggle in **Others**), `F3` Performance HUD, `F7` First-Person camera, `F8` Vehicle Camera Auto-Center. The game window displays `Americas | MiamiVice` with live FPS and frame time telemetry.

<details>
<summary>Building from source (Rust / MSVC)</summary>

Requires Windows 10/11 (64-bit), MSVC Build Tools, and the Rust toolchain in `rust-toolchain.toml`.

```powershell
# Release / distribution binaries
cargo build --profile dist -p mivc --bin victory
copy target\dist\victory.exe .\victory.exe

cargo build --release --manifest-path launcher\Cargo.toml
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

### Frame Rate Benchmarks

<details open>
<summary><strong>v1.0.6 Verification & Compatibility Baseline</strong></summary>

| System Specs (CPU · GPU · RAM · Storage) | Preset | Resolution & Upscaler | Frame Gen | Measured Result | Notes |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series S (Auto-Optimize) | 1080p · DLSS Balanced/Quality | **Auto (FSR 3 FG 2x) + Reflex** | **26.5 - 28.2 raw fps (~56 shown)** | Warm HDD open-world free roam in `152.1s - 274.0s`; `4606 MB` auto stream budget (`3977 MB` title pool kept cleanly); `0` `StarvedFrames`, `0` `LowerCalls`, `0` `KEPT_DROPPED`, `0` dropped one-shot bakes; crisp NPC faces & skin |
| **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series X | 1080p · DLSS Balanced/Quality | **Auto (FSR 3 FG 2x) + Reflex** | **17.9 - 23.2 raw fps (37 shown HUD)** | Warm HDD boot-to-3D in `145.8s`; `5.8 GB` VRAM (`+0.8 GB` shared spill); streamed pool smoothly tuned `6236 -> 4606 MB`; `0` dropped draws |
| **Core i5-11400F · RTX 3060 12 GB · 16 GB · HDD** | Standard | 720p / 1080p · Upscaled | **OFF** | **~30 fps (cap)** | Enters free roam reliably; `12 GB` cards remain uncapped (`>= 11.5 GiB` threshold) with protected one-shot face/skin bakes |

</details>

<details>
<summary><strong>v1.0.4 Benchmarks Archive (CPU-Bound Microbenchmark & HDD Baseline)</strong></summary>

| System Specs (CPU · GPU · RAM · Storage) | Preset | Resolution & Upscaler | Frame Gen | Outdoor Raw FPS | Interior Raw FPS | CPU Prep / Frame | Notes |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series S | 1280x720 · DLSS Performance | **OFF** | **13.9 - 14.7 fps** (+26% to +39%) | **10.3 - 10.9 fps** | **48.5 - 53.9 ms** (-40%) | GPU wait near 0 ms (~88% busy); `thin` translation reduced 38% (`385.5 -> 240.5 ms`); memcpy down 48% |
| **Ryzen 5 3600X · RTX 3080 10 GB · 16 GB · HDD** | Xbox Series X | 1080p · DLSS Quality | **OFF** | CPU-limited parity | -- | -- | Same CPU-bound frame prep ceiling with higher VRAM budget |

</details>

### Loading Screen Times (Measured on Pre-Warmed vs Pre-Fix HDD)

| Load Stage | Storage & State | Measured Time | Notes |
| :--- | :--- | :--- | :--- |
| **Boot to Main Menu** | HDD · Warm shader/PSO cache | **51.5s - 68.5s** | `MIVC_HOLD_PIPELINES=0` enters menu without waiting on full shader holds while background-warming used & bake pipelines |
| **Story / Open-World Load** | Mechanical HDD (`v1.0.6` tuned) | **2m 26s - 4m 34s (145.8s - 274.0s)** | Down from `8m 36s` (`515.9s`) pre-fix via `MIVC_DSTORAGE_HDD_CONCURRENCY=4`, status-safe elevator sort, urgent mip prioritization, and `2 GiB` bounded SSD hot-seek cache (`~51%` open-world hit rate) |
| **Cutscene & Area Streaming** | Mechanical HDD vs NVMe / SATA SSD | **Zero blackouts on entry** | One-shot bake protection + waiting on on-disk cached graphics blobs eliminates black cutscene entry frames even with `MIVC_HOLD_PIPELINES=0` |

---

## What's Changed (v1.0.6)

- **Zero Dropped One-Shot Character/Face Bakes & Non-Black Fast Entry (`mivc-gpu`):** Separated true one-shot `BAKE_PIXEL_SHADERS` character/skin/decoration/LUT passes from repeating compute dispatches so compute work can never exhaust `LASTING_BANK` or permanently drop a face/skin bake. Updated `MIVC_HOLD_PIPELINES=0` to wait on one-shot bakes and on-disk cached graphics blobs while background-warming `drawn-pipelines.txt`, `dispatched-pipelines.txt`, and `BAKE_PIXEL_SHADERS`, eliminating black cutscene entry frames and blank/black NPC skins.
- **Smooth 8–12 GB VRAM Stream Budgeting & Reduced Mip Thrashing (`mivc-gpu`):** Replaced the hard `< 10 GiB -> budget / 3` cliff in `auto_stream_budget()` with a headroom-proportional curve (lifting `RTX 3080 10 GB` stream budget from `3,094 MB` to `4,606 MB` while keeping `>= 11.5 GiB` GPUs uncapped), and increased `kept_limit()` from `target / 24` (`128..512 MiB`) to `target / 14` (`192..768 MiB`). Verified `0` `StarvedFrames`, `0` `LowerCalls`, `0` `KEPT_DROPPED`, and view-heap peak `341,413 <= 606,782`.
- **Sub-5-Minute Mechanical HDD Streaming (`mivc-hle` DirectStorage):** Added barrier-safe `(source, offset)` elevator sorting per `Command::Status` segment, urgent priority queueing for real-time/mip buffer reads (`HDD_URGENT_STREAK_MAX = 6`), parallel SATA NCQ queue depth (`MIVC_DSTORAGE_HDD_CONCURRENCY=4` instead of serialized `1`), and a bounded `2 GiB` small-read (`<= 512 KiB` source / `<= 1 MiB` dest) SSD hot-seek cache (`MIVC_DSTORAGE_HDD_CACHE_MB=2048`), cutting warm HDD boot-to-3D times from `8m 36s` down to `2m 26s - 4m 34s`.
- **`MiamiVice.exe` Launcher (`v1.0.6`) Auto-Optimize & Env Sync:** Synced `MIVC_DSTORAGE_HDD_CONCURRENCY=4` and `MIVC_DSTORAGE_HDD_CACHE_MB=2048` into `build_launch_env()`, relaxed the forced `MIVC_KEPT_MIPS_MB=256` cap to `<= 8,500 MB` VRAM GPUs so `10 GB+` cards use dynamic kept-mip sizing, and tuned `apply_auto_optimize()` to select `Xbox Series S` on constrained `<= 10.5 GB VRAM` + `16 GB RAM` / `HDD` setups for ~30% higher raw & FG open-world FPS.

<details>
<summary>Previous Release: v1.0.51 Summary</summary>

- Synced 85 upstream compatibility commits (`#939` placed-view SRV/UAV rebuild, `#1256`/`#889` memory reaping, `#1162` RAM floor, `#1122` budget scaling, Ada/Blackwell MFG unlocker, AVX2 shadow diffing, `F8` auto-center toggle) and fixed launcher env mismatches (`LARP_FRAME_RATE=1000`, `LARP_TEXTURE_DETAIL`, `blobs*` PSO scanning, PlayStation control labels).

</details>

---

## Credits

- **[Marvisak/VIctory](https://github.com/Marvisak/VIctory)** -- original D3D12.X runtime, loader, HLE, and shader translator
- **[gamingwithhomie/larp](https://github.com/gamingwithhomie/larp)** -- upstream compatibility runtime, shader replacements, frame generation, and overlay improvements
- **[arshiatxd/Drift-Lift](https://github.com/arshiatxd/Drift-Lift)** -- PlayStation and Xbox controller layout image assets

---

## License

Licensed under the **GNU General Public License v3.0 or later** -- see [LICENSE](LICENSE). Asset compliance is enforced via `cargo xtask policy` (see [docs/asset-policy.md](docs/asset-policy.md)).
