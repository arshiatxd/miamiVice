# Benchmark procedure

Every change that claims a speed-up, fewer stream refusals or shorter loading
is measured with this procedure, against the previous release's baseline.

## 1. Numbers from a log (automated)

```powershell
cd "F:\ggs\gith mvice"
cargo xtask logstats "$env:LOCALAPPDATA\MiamiVice\logs\miamivice-<n>.log"
```

Several logs can be passed at once; the output is one Markdown table row per
log, followed by details per log. The columns are:

| Column | Meaning |
|---|---|
| Length (min) | First to last timestamp in the log |
| Launch to world (s) | Log start to the first five-second window with 500 or more draws a frame (5 s resolution) |
| Pipeline hold done (s) | Log start to the line saying the title's render phases are built |
| Avg FPS | Frames over seconds across the windows that show the world |
| 1% low FPS | Estimate: 1000 over the frame-weighted mean of each window's 99th percentile frame time |
| Median FPS | Median of the world windows' FPS; a few long stalls do not pull it down |
| Refusals/min | All streamed-memory refusals, over the minutes from the first world window to the end |
| Peak refusals/60 s | The largest count in one "in the last 60 s" refusal line (used for the 80% target) |
| Stalls (longest s) | Distinct "no frame begun" stalls, and the longest one |
| Pipeline waits (max ms) | Draws that waited for their pipeline during play, and the longest wait |
| Audio underruns (decoder/title) | Times the game's mixer took more sound than was decoded: in all (our decoder late / the game late to refill its input). Read from the once-a-minute audio line; n/a in logs from before it existed |
| Audio gap max (ms) | The longest wait between two passes of the sound decoder; past 20 ms the sound can crackle |
| Seq. warm | Whether the HDD sequential warm read ran at startup |
| Notes | Device removed, low commit headroom, cache writes paused, no clean end |

The FPS columns count the title's own frames, not frames added by frame
generation. Frame-generation output FPS is read from the F9 overlay by hand.

## 2. Runs that need someone at the game

Keep everything fixed between the runs you compare: same save, same preset,
resolution, upscaler and frame generation, same install and cache drives, no
other heavy programs running. Do one warm-up launch first so the shader cache
is complete; a run that is still building pipelines is not comparable.

Always quit through the game's menu or by closing the window, so the log gets
its clean end line. Note the log file name after each run.

### 2.1 Loading time (twice with HDD sequential order on, twice off)

The switch is in the launcher: Performance tab, Storage and DirectStorage
Streaming, "HDD Sequential I/O Reader".

1. Restart the PC once before the first run of each pair, so both start
   without the OS file cache.
2. Start a stopwatch when you click Play in the launcher.
3. Stop it when you can move the character (launch to control).
4. From the pause menu, load the same save. Time from confirming the load to
   control (save load to control).
5. Quit and write down both times and the log name.

### 2.2 Free roam (5 minutes)

1. Load the same save, wait 30 s after you get control.
2. Drive the same route for 5 minutes, through the densest part of the city
   you can reach.
3. Note the F9 overlay FPS (with and without frame generation) at the start,
   the middle and the end, and anything visible: missing textures, pop-in,
   smearing, outlines.
4. Quit and note the log name.

### 2.3 Cutscenes

Play three cutscenes in a row and note any missing textures or models.

### 2.4 Audio with HDD sequential order on

Play 30 minutes with the switch on and note any crackle or lag in sound, with
the minute it happened. Then run the parser over the log: the audio columns and
the "audio:" detail line show whether our decoder or the game fell behind.

## 3. Comparing

Run the parser over the old and new logs together and paste the table into the
results file, next to the hand-timed numbers. A target counts as met only when
the numbers show it.
