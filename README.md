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
  <a href="#whats-changed">Changes</a> |
  <a href="#credits">Credits</a> |
  <a href="#license">License</a>
</p>

MiamiVice is a Windows / DirectX 12 compatibility runtime (`MiamiViceRuntime.exe`, crates `mivc-*`) with a desktop launcher (`MiamiVice.exe`). The launcher picks settings for your PC, prepares shaders, manages mods and saves, and starts the game. It works on NVIDIA and AMD graphics cards.

> [!IMPORTANT]
> **This repository contains no game files, keys, shaders or executables.** You supply your own copy, dumped from your own console. Nothing here removes DRM or connects to online services; translated shaders, caches and saves stay on your PC.

---

## Features

**Graphics**
- Upscaling: NVIDIA DLSS, AMD FSR (FSR 4 on AMD cards that have it, else FSR 3.1), or the game's own.
- Frame generation: NVIDIA DLSS FG (RTX 40/50, and RTX 20/30 through [dlssg_sm86](https://github.com/sdli1995/dlssg_for_sm86)), AMD FSR 3 FG, Intel XeSS FG (2x to 4x on any card) and MiamiVice MVFG (2x to 8x on any card). The HUD is kept out of generated frames.
- NVIDIA Reflex, AMD Anti-Lag 2, HDR, borderless or windowed, any resolution your screen offers.
- Auto-Optimize: reads your card, video memory, CPU, RAM, screen and drive, and sets resolution, upscaler, frame generation paced to your refresh rate, shadows, world density, streaming and the advanced in-game options.
- An Advanced dropdown in each Graphics section with every in-game option that belongs there.

**Performance and streaming**
- Built-in shader translator with separate NVIDIA and AMD caches, pipeline warm-up before play, and Pause / Resume / Cancel for every job.
- HDD mode: reads in an order that suits a mechanical disk while loading, and an optional HDD layout that copies streamed data in read order to an SSD cache.
- A disk texture store, so decoded textures load without being decoded again.

**Launcher**
- Controller and keyboard remapping for DualSense, DualShock 4, Xbox Series, Xbox 360 and keyboard and mouse, with tap, hold and two binds per action.
- Save Manager: save list, editor (cash, Criminal Status, Love Meter, health, armour, ammo, time of day, cheats), one-click backups and restore, and Xbox cloud saves (experimental).
- Mod Manager: install, switch on or off, update and remove mods and script hooks (see [Mods](#mods)). Every download is checked against a fixed SHA-256 and scanned with Windows Defender.
- Plain explanations beside every setting, dark and light themes, a guided tour, updater and uninstaller.

---

## Quick Start

1. Download `MiamiVice-Setup-v1.1.1.exe` or `MiamiVice-v1.1.1-win64.zip` from [Releases](https://github.com/arshiatxd/miamiVice/releases) and install it, preferably on an SSD.
2. Start `MiamiVice.exe`. A short tour shows where everything is.
3. Click **Play** and pick the folder with `game_scarlett_master.exe`. Cache and save folders go to your fastest SSD unless you choose others.
4. *(Optional)* In **Performance > Upscaler SDKs**, fetch NVIDIA DLSS, AMD FSR, the Intel XeSS SDK or, on RTX 20/30, dlssg_sm86.
5. *(NVIDIA, recommended)* Raise the driver's shader heap to 2048 MiB once, against `0x887A0005` crashes: in the in-game menu (F1) under **Memory & Driver Heap**, or from an Administrator PowerShell in the install folder: `.\MiamiViceRuntime.exe nv-profile --mb 2048`.
6. In **Performance**, run **Compile All + Warm** to prepare shaders before the first run.
7. In **Graphics & Display**, click **Auto-Optimize**, then **Play**.

<details>
<summary>Building from source (Rust / MSVC)</summary>

Needs Windows 10/11 64-bit, the MSVC Build Tools and the Rust toolchain in `rust-toolchain.toml`.

```powershell
cargo build --profile dist -p mivc --bin MiamiViceRuntime
cargo build --release --manifest-path launcher\Cargo.toml
```

The runtime is `target\dist\MiamiViceRuntime.exe`; the launcher, setup and uninstaller are in `launcher\target\release`.

</details>

---

## In-Game Shortcuts

| Key | What it does |
| :--- | :--- |
| `F1` (or `F10`) | MiamiVice settings menu: display, upscaling and frame generation, frames, controls, HUD, memory, loaded mods |
| `F3` (or `F9`) | Performance overlay: frame rate, frame times, CPU, GPU and video memory |
| `F7` | First-person view (when the First-Person mod is on) |
| `F8` | Vehicle camera auto-center on or off |
| `F2` | Kerosene mod menu (when installed) |
| `F4` | VISE menu, or the ScriptHook VI sample trainer (when installed; use one of them at a time) |
| `F5` | Modmee Character Editor (when installed) |

On a controller the F1 menu opens with View + Menu, or LB + RB + View.

---

## Mods

The Mod Manager's **Script Hooks & Mods** card installs these from their official releases. A mod that needs a hook is greyed out until that hook is installed and on.

| Mod | What it is | Needs | Key | License |
| :--- | :--- | :--- | :--- | :--- |
| [ScriptHook VI](https://github.com/modpapi/scripthook-vi) by modpapi | Script hook and native SDK for `.asi` script mods, with a sample trainer | - | F4 | GPL-3.0 |
| [Kerosene](https://github.com/ACDevkit/Kerosene) by ACDevkit | Story-mode mod menu and trainer (includes the ViceHook hook) | - | F2 | MIT |
| [VISE](https://github.com/letilav0/VISE) by letilav0 | Script extender for C++ and Luau plugins, with its own menu and mouse and keyboard plugin | - | F4 | MIT |
| [Modmee Character Editor](https://github.com/Modmee/modmee-character-editor) by Modmee | Character editor: body, hair, clothes and whole looks | VISE | F5 | GPL-3.0 |
| [No Top Gradient](https://gta6-mods.fr/en/no-top-gradient/) by SCRAT | Removes the dark gradient at the top of the screen | - | - | not stated |

Other `.dll` and `.asi` mods can be added with **Install Mod**. For Smooth Motion on RTX 30, see [NVSmooth30](https://www.nexusmods.com/site/mods/2344). Close the game before installing, switching or removing a mod.

---

## System Requirements

Windows 10/11 64-bit and a DirectX 12 graphics card are needed on every tier. The game is mostly limited by the CPU, so a fast CPU matters more than a fast card.

| Tier | CPU | RAM | Graphics card | Storage | What to expect |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Minimum** | 6 cores / 12 threads with AVX2 (Ryzen 5 3600, Core i5-10400) | 16 GB | 6 GB (RTX 2060, RTX 4050 Laptop, RX 5700) | SATA SSD (an HDD works, with longer loads) | Xbox Series S or Low at 1080p upscaled, 2048 texture cap: about 10 to 15 fps, roughly double with 2x frame generation |
| **Playable** | Core i5-12400HX, Ryzen 5 5600X or newer | 24 GB | 6 to 10 GB (RTX 4050 Laptop, RTX 3080) | NVMe SSD | Xbox Series S at 1080p DLSS Quality: 26 to 30+ fps, 55 to 68 fps with 2x frame generation |
| **High** | Ryzen 7 7800X3D, Core i5-12600K or newer | 32 GB | 12 to 16 GB (RTX 4070 or above, RX 6800 XT, RX 9070 XT) | NVMe SSD | Xbox Series X, High or Ultra; ray tracing needs 12 GB of video memory |

### What Auto-Optimize picks for your memory

| Video memory | System RAM | Console mode | Texture cap | Resolution | Ray tracing |
| :--- | :--- | :--- | :--- | :--- | :--- |
| Under 5.5 GB | any | Xbox Series S | 1024 | 720p upscaled | off |
| 5.5 to 10 GB | 16 GB or less, or game on an HDD | Xbox Series S | 2048 | 1080p upscaled | off |
| 8 to 10 GB | more than 16 GB, game on an SSD | Xbox Series X | 2048 | 1080p upscaled | off |
| 10 to 15 GB | 16 GB or less | Xbox Series S | 2048 | 1080p | off |
| 12 GB or more | more than 16 GB, more than 12 CPU threads | Xbox Series X | full | 1080p (1440p from 14 GB, on an SSD) | on with a card that supports it |

- **Page file:** keep one of at least 8 to 16 GB on an SSD (16 GB with 16 GB of RAM). Without it the game can stop when memory runs short while textures stream.
- **Free space:** MiamiVice takes about 0.2 GB. Keep 15 GB free on the cache drive: below 15 GB the launcher warns, and below 6 GB the texture store stops writing.

---

## What's Changed

### v1.1.1

- **Mods:** the F2 menu is gone; the Mod Manager installs ScriptHook VI, Kerosene (now on F2), VISE, Modmee Character Editor and No Top Gradient from pinned releases, with on/off, update, uninstall and hook requirements. Mods beside ViceHook are left to it, so Kerosene no longer loads twice or fails with error 126. ScriptHook VI is started by the runtime.
- **Xbox cloud saves (experimental):** download your cloud saves into the local saves and send them back, through LotteWS's Xbox Save Transfer and the Xbox app's own sign-in.
- **Intel XeSS frame generation** (2x to 4x) on NVIDIA, AMD and Intel cards, with the SDK fetched from Intel's release.
- **Auto-Optimize** also sets the advanced in-game options for your card and CPU.
- **Audio on an HDD:** HDD mode now only shapes reads while loading, and audio archives are read as with HDD mode off, which removes the crackle and noise in play.
- **AMD Radeon:** driver shader-compiler faults are caught instead of ending the game, cards are recognised by device id, RDNA 2 world-entry and RX 6000 cutscene crashes are worked around, AMD's own frame generation swap chain and Anti-Lag 2 are available, and FSR versions can be pinned.
- **RTX 20/30:** DLSS frame generation and a faster DLSS upscaler through dlssg_sm86, fetched by the launcher.
- **Saves:** the editor now also sets time of day, health, armour, ammo, consumables and cheats (from Save Garage).
- **Launcher:** Advanced options as a dropdown in each Graphics section, the explanation box follows the page as it scrolls, plain explanations for every setting, and a cleaner Save Manager.
- **Audio:** in-world speaker gain and an off switch against crackling TVs and phone calls.

### v1.1.0

- **6 GB cards:** a larger stream pool floor, an emergency streaming pause against memory-pressure deadlocks, and 2048 textures kept on 6 GB cards with 16 GB of RAM or more.
- **Stability ports:** fence lifetime, hybrid-laptop adapter choice, Streamline validation, tile unmap ordering, view-heap fallbacks, barrier normalization and more from upstream.
- **Sharper textures:** the game's own texture bias restored on every preset.
- **No more crash on closing the launcher** while the game runs; full-session logs.

<details>
<summary>Earlier releases</summary>

- **v1.0.8:** runtime renamed to `MiamiViceRuntime.exe`; surface flicker fixed; startup pipeline hold fixes; HDD seek detection; NVIDIA shader heap check.
- **v1.0.7:** warm HDD boot to the world in about 1 to 1.5 minutes; F1 and F3 overlays; uninstaller; in-place updater.
- **v1.0.6:** no more dropped face and skin bakes; better stream budget for 8 to 12 GB cards.
- **v1.0.51:** memory reaping, MFG unlocker on RTX 40/50, F8 auto-center.

</details>

---

## Credits

MiamiVice builds on the work of these projects and their authors:

**Runtime**
- [Marvisak/VIctory](https://github.com/Marvisak/VIctory): the original Xbox Series compatibility layer MiamiVice comes from.
- [larpcity/larp](https://github.com/larpcity/larp), [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp): the larp runtime and its fixes.
- [iceboerg00/larp-amd](https://github.com/iceboerg00/larp-amd): AMD Radeon support and Intel XeSS frame generation (itself from MrEikka/jaxe).
- [lobomfz/VIctory-xmem](https://github.com/lobomfz/VIctory-xmem), [ToLIManl/VIctory-Hydra](https://github.com/ToLIManl/VIctory-Hydra), [bymsec/victory-rx580](https://github.com/bymsec/victory-rx580): memory, NVIDIA and ScriptHook VI host work.
- [arshiatxd/Drift-Lift](https://github.com/arshiatxd/Drift-Lift).

**Frame generation and upscaling**
- [ShyVortex/dlss-unlocked](https://github.com/ShyVortex/dlss-unlocked) (MIT): the RTX 20/30 DLSS unlock setup.
- [sdli1995/dlssg_for_sm86](https://github.com/sdli1995/dlssg_for_sm86) (MIT): DLSS frame generation on RTX 20/30; its NVIDIA files keep NVIDIA's terms.
- [ItsAdeline/NVSmooth30](https://github.com/ItsAdeline/NVSmooth30) (MIT): Smooth Motion on RTX 30.
- Intel's [XeSS SDK](https://github.com/intel/xess), fetched unmodified under the Intel Simplified Software License.
- The Anti-Lag 2 integration came to larp-amd from eikkapine/jaxe via RedHex; the DSP gain switch is an idea from the Gimzzy build.

**Mods and saves**
- [modpapi/scripthook-vi](https://github.com/modpapi/scripthook-vi), [ACDevkit/Kerosene](https://github.com/ACDevkit/Kerosene), [letilav0/VISE](https://github.com/letilav0/VISE), [Modmee/modmee-character-editor](https://github.com/Modmee/modmee-character-editor), and SCRAT for No Top Gradient. Mods keep their authors' credits and license files in their install folders.
- [NotHGM/save-garage](https://github.com/NotHGM/save-garage) (GPL-3.0 with the additional terms in [docs/notices/save-garage-NOTICE.txt](docs/notices/save-garage-NOTICE.txt)): the save editor's time of day, health, armour, ammo, consumable and cheat edits are ported from Save Garage 1.56.0. They are a modified version made for MiamiVice, not the official Save Garage, and NotHGM does not make, check or support them. The cheat table comes from EizoVoid's [GTA-VI-61-CheatCodes-Unlocker](https://github.com/Eizovoid/GTA-VI-61-CheatCodes-Unlocker) (GPL-3.0). To support the original: https://savegarage.dev/support
- [LotteWS/Xbox-Save-Transfer](https://github.com/LotteWS/Xbox-Save-Transfer) (GPL-3.0): Xbox cloud saves.

Based on Save Garage by NotHGM (https://github.com/NotHGM/save-garage)

---

## License

Licensed under the **GNU General Public License v3.0 or later**; see [LICENSE](LICENSE). Asset compliance is checked with `cargo xtask policy` (see [docs/asset-policy.md](docs/asset-policy.md)).
