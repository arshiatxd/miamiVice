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

1. **Download the latest release** from the [Releases](https://github.com/arshiatxd/miamiVice/releases) page and extract it to a local folder.
2. *(Optional)* Run `Get-NVIDIA-DLSS.cmd` or `Get-AMD-FSR.cmd` to download official NVIDIA Streamline / AMD FidelityFX binaries locally for DLSS or FSR support.
3. Launch **`MiamiVice.exe`**.
4. Open **Game & Paths** and select your local title executable.
5. Open **Performance** and run **Compile All + Warm** to pre-build your shader and PSO cache (optional, reduces in-game stutter).
6. Return to **Home**, open **Quick Settings** (gear icon) to pick a preset or click **Auto-Optimize**, and press **Play**.

CLI profiles (`scripts\run_sx.cmd` and `scripts\run_ss.cmd`) are also included if you prefer launching without the GUI (`set "VICTORY_GAME_DIR=X:\path\to\title"` first).

<details>
<summary>Building from source (optional, for developers)</summary>

Requires Windows 10/11 (64-bit), MSVC build tools, and the Rust toolchain pinned in `rust-toolchain.toml`.

```powershell
# Runtime (dist profile enables fat LTO, single codegen unit, and x86-64-v3 AVX2)
cargo build --profile dist --bin victory
copy target\dist\victory.exe target\release\victory.exe

# Desktop launcher (size-optimized release build)
cargo build --release --manifest-path launcher\Cargo.toml
copy launcher\target\release\MiamiVice.exe .\MiamiVice.exe
```

</details>

---

## The Launcher

`MiamiVice.exe` is a compact (`~5.6 MB`) native desktop launcher with Light and Dark themes, bidirectional `F1` menu sync, and built-in tooling:

- **Home & Quick Settings:** One-click Play button, minimal quick-settings popover (Preset, Display Mode, Resolution, Upscaler, GPU Cache Route, Frame Lock slider, Auto-Optimize), theme toggle, and a subtle top-left GitHub update notifier (`Download Now` / `Later`).
- **Graphics:** Resolution, display mode, upscalers (DLSS, FSR, Native), frame generation, ray tracing, mip/anisotropy controls, and **CPU Draw-Call Boost** to lower scene draw-call overhead on CPU-limited systems.
- **Performance & Built-In Shader Compiler:**
  - Compiles shaders to DXIL and warms D3D12 PSOs upfront while tracking shader counts, PSO health, and separate NVIDIA / AMD vendor caches.
  - **Multi-Project Compatible:** The **Project Folder** and **Compiler Engine** selectors allow using the built-in compiler with other compatible projects too, with MiamiVice as the default and most compatible runtime.
- **Game & Paths:** Path configuration with automatic GPU, VRAM, AVX2, and SSD/HDD drive detection.
- **Controls:** Supports **Controller Only**, **Keyboard & Mouse Only**, and **Both (Controller + KB/M)** simultaneously, with mouse sensitivity, Y-axis invert, scroll-wheel weapon cycling, optional W/S vehicle triggers, and categorized keybind editing.
- **Save Manager:** Lists detected save slots (`SARC*`) with mission name and completion progress, loads live values directly from the selected save, allows editing finances, relationship, criminal status/tier/flags, health, character meters, world clock, outfits, and character attributes, and automatically backs up the slot to `slot_backups/` before saving.
- **Others:** Desktop shortcut installer (`miamivice.ico`), settings save, diagnostics export, expandable debug toggles, live hardware log, and repository link.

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

Measured in-game at **1280x720 (DLSS Performance, Frame Generation OFF, raw FPS)** on a mid-range 6C/12T test system (**Ryzen 5 3600X, 16 GB RAM, RTX 3080 10 GB, HDD**):

| Metric | Before Optimization | After Optimization | Improvement |
| :--- | :--- | :--- | :--- |
| **Outdoor Raw FPS** | 10.0 - 11.6 fps | **13.9 - 14.7 fps** | **+26% to +39%** |
| **Steady Interior Raw FPS** | -- | **10.3 - 10.9 fps** | -- |
| **Median Frame Time (Outdoor)** | 79 - 89 ms | **68 - 73 ms** | **-14% to -23%** |
| **CPU Submission Prep / Frame** | 81.5 ms | **48.5 - 53.9 ms** | **-40%** |
| **Memory Copy Time (`copies`)** | 46.7 ms | **24.1 - 24.7 ms** | **-48%** |
| **Command-List Translation (`thin`)** | 385.5 ms (all threads) | **240.5 - 258.0 ms** | **-38%** |

Even on an RTX 3080, GPU wait time sits near `0 ms` (`~88%` busy) -- confirming that raw performance on older 6-core CPUs is strictly CPU-bound. Faster single-thread CPUs and NVMe storage scale directly from these reductions.
Similar results during 1080p DLSS Quality (Xbos Series X) Preset.
---

## What's Changed

- **AVX2 Memory & CPU Hot Paths:** Replaced Zen 2-slow `rep movsb` in `safecopy.rs` with an AVX2 128-byte/32-byte burst copy keeping full fault-recovery semantics; added `thread_local!` buffer reuse in `texback.rs`; lowered multi-threaded refresh/fill dispatch thresholds; fixed helper thread priority so `thin` translation never starves submission prep; enabled `x86-64-v3` and fat-LTO `dist` builds.
- **Selective Upstream Optimizations:** Integrated proven batching, split-submit, write-watch, and DirectStorage handle-I/O tuning (`VICTORY_JOIN_PARTS=24`, `VICTORY_JOIN_LISTS=128`, `VICTORY_CARD_BATCH=1`, `VICTORY_SUBMIT_SPLIT=1`, `VICTORY_ASK_FIRST=1`, `VICTORY_OFF_LINE=1`, `VICTORY_HOST_FLOAT=1`) while keeping MiamiVice's lock-free `land.rs` pool, overlay, and input systems.
- **Full Keyboard & Mouse + Save Editor:** Added native KB/M + simultaneous `Both` input mode with `victory-keybinds.cfg`, plus pure-Rust LZ4 / signed-byte JOAAT / `JSAV` save inspection and editing in `victory save-tool` and the launcher.
- **Lightweight Launcher (`MiamiVice.exe`):** Cut binary size in half (`11.29 MB -> 5.60 MB`) via `-Oz` fat LTO and asset optimization, added multi-project shader compilation, GitHub auto-update checking, and a clean Save Manager UI.

---

## Credits

MiamiVice builds on the work of the broader open-source compatibility-layer community:

- **[Marvisak/VIctory](https://github.com/Marvisak/VIctory)** -- original D3D12.X runtime, loader, HLE, and shader translator
- **[readmet3xt-lab/foxhound](https://github.com/readmet3xt-lab/foxhound)** -- split-submit, card compare batching, off-line prep, and relay optimizations
- **[trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA)** (Ethan Anderson) -- Streamline DLSS / frame-generation integration and GPU tuning
- **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)** (Yve) -- fast-core CPU sets, helper priority, and joined submission work
- **[edsuuu/VI-BR-PORT](https://github.com/edsuuu/VI-BR-PORT)** (qlfu) & **[TaynanGT/Vice-Tay](https://github.com/TaynanGT/Vice-Tay)** (DoubleGhosty) -- community compatibility and shader/runtime enhancements
- **[lobomfz/VIctory-xmem](https://github.com/lobomfz/VIctory-xmem)**, **[ProjectLeonida/mandy](https://github.com/ProjectLeonida/mandy)**, and **[ReTerryDavis/ReVIctory](https://github.com/ReTerryDavis/ReVIctory)** -- architectural inspiration, benchmarks, and repository standards
- **Microsoft (`silicon-rans`)** -- underlying runtime reference tooling

---

## License

Licensed under the **GNU General Public License v3.0 or later** -- see [LICENSE](LICENSE). Asset policy is enforced via `cargo xtask policy` (see [docs/asset-policy.md](docs/asset-policy.md)).
