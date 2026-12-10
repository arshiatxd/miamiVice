# MiamiVice v1.1.1 benchmarks

Procedure: [docs/benchmarking.md](docs/benchmarking.md). Log rows come from `cargo xtask logstats`; frame-generation output FPS is read from the F9 overlay.

## 1. Automated checks (2026-12-10)

| Check | Result |
| :--- | :--- |
| `cargo xtask policy` | 590 files ok, exit 0 |
| `cargo test -p mivc-gpu -p mivc-pipeline -p mivc-core -p mivc-hle -p mivc-loader -p mivc-game` | core 26, game 62, gpu 318 (21 ignored), hle 245 (5 ignored), loader 9, pipeline 3 passed; 0 failed; exit 0 |
| `cargo test --manifest-path launcher/Cargo.toml` | 47 + 5 + 3 passed; 0 failed; exit 0 |
| `mivc-shader` crate tests | 27 passed (run with each shader port) |
| Uncommitted changes in `crates/mivc-shader/src` and `shader_cache.rs` | none (the committed changes there were approved by the owner) |

## 2. Baseline: runs from builds before the v1.1.1 port pass

These are the last eight game logs on the test PC, all from builds made before the AMD/frame-generation ports of 2026-12-10. The logs do not record which preset, upscaler or frame generation each run used, so treat them as a baseline for comparison, not as v1.1.1 results.

| Log | Length (min) | Launch to world (s) | Pipeline hold done (s) | Avg FPS | 1% low FPS | Median FPS | Refusals/min | Stalls (longest s) | Pipeline waits (max ms) | Seq. warm | Notes |
|---|---|---|---|---|---|---|---|---|---|---|---|
| miamivice-1796881736 | 1.8 | 79 | 59 | 23.3 | 4.6 | 9.9 | 0 | 0 (0) | 0 (0) | on | commit headroom low x1 |
| miamivice-1796881377 | 5.9 | n/a | 170 | n/a | n/a | n/a | n/a | 0 (0) | 0 (0) | off | did not reach the world |
| miamivice-1796880539 | 7.9 | 269 | 222 | 7.6 | 1.3 | 8.6 | 0 | 0 (0) | 10 (7309) | on | commit headroom low x1 |
| miamivice-1796868147 | 4.9 | 240 | 186 | 16.2 | 4.1 | 9.4 | 0 | 0 (0) | 1 (814) | on | - |
| miamivice-1796865903 | 14.7 | 661 | 571 | 4.5 | 0.8 | 4.0 | 0 | 1 (20) | 1 (281) | on | commit headroom low x1 |
| miamivice-1796855815 | 1.2 | n/a | n/a | n/a | n/a | n/a | n/a | 0 (0) | 0 (0) | on | did not reach the world |
| miamivice-1796848707 | 44.2 | 267 | 240 | 14.6 | 4.8 | 15.2 | 0 | 2 (20) | 18 (12557) | on | device removed; cache writes paused; no clean end |
| miamivice-1796831024 | 4.3 | 212 | 177 | 9.6 | 3.4 | 10.0 | 0 | 0 (0) | 1 (1323) | on | commit headroom low x1 |

What they show: no stream refusals in any run; first-use pipeline waits up to 12.6 s in the long run; low commit headroom in most runs (keep the page file at 8-16 GB on an SSD); one device removal in the 44-minute run.

## 3. v1.1.1 runs that need someone at the game

One warm-up launch first (so the shader cache is complete), the same save and spot every run, nothing else heavy running. After each run, send the newest `%LOCALAPPDATA%\MiamiVice\logs\miamivice-*.log` name and the F9 overlay's frame-generation FPS.

Checklist:

1. **Matrix:** for each preset (Series S, Series X, Low, Medium, High, Ultra), play 3 minutes with each upscaler (DLSS, FSR, Native) and each frame generation the card supports (Off, DLSS FG, FSR 3, MVFG). Confirm in F9 that the chosen upscaler and generator are the ones running. Note any visible artifact (flicker, smearing, black frames, HUD ghosting).
2. **Loading:** time launch to world with HDD sequential order on and off (launcher Storage page), same save, two runs each.
3. **Audio:** with HDD sequential order on, drive through the city for 5 minutes and listen for crackle or dropouts (TVs and phone calls: try `MIVC_DSP_GAIN=0.5` if they clip).
4. **Mods:** install, use, uninstall and check for updates for each bundled mod in the Mod Manager.
5. **Weather and autosave:** play through one weather change and one mission autosave; confirm the save loads.
6. **AMD only:** one run each with `MIVC_FSR_FG_PROXY=1` and `MIVC_ANTILAG2=1`.

| Preset | Upscaler | Frame gen | Avg FPS | 1% low | FG output FPS | Refusals/min | Stalls | Artifacts | Log |
|---|---|---|---|---|---|---|---|---|---|
| Series S | DLSS | Off | | | | | | | |
| Series S | DLSS | DLSS FG | | | | | | | |
| Series S | FSR | FSR 3 | | | | | | | |
| Series S | Native | Off | | | | | | | |
| Series X | DLSS | DLSS FG | | | | | | | |
| Low | FSR | FSR 3 | | | | | | | |
| Medium | DLSS | DLSS FG | | | | | | | |
| High | DLSS | DLSS FG | | | | | | | |
| Ultra | DLSS | DLSS FG | | | | | | | |
| (any) | (any) | MVFG | | | | | | | |

| Load test | Run 1 (s) | Run 2 (s) |
|---|---|---|
| HDD sequential order on | | |
| HDD sequential order off | | |
