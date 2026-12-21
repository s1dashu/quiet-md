# Launch, open and input timing (any build)

Measures shipped (release) builds of every version the same way, without devtools: a small library, `qperf.dylib`, is injected into the app with `DYLD_INSERT_LIBRARIES` and timestamps what the app does from inside. Results and the method behind the numbers: [docs/performance/baseline-0.1.14-0.2.1.md](../../../docs/performance/baseline-0.1.14-0.2.1.md).

| File | What it does |
|---|---|
| `qperf.m` | The injected library. Logs, in ms since the process's exec (the kernel's start time): the first window ordered in, every frame handed to the GPU with the main thread's work on it (since it woke or since the frame before), when the GPU finished it, the display link's target time for it and Metal's `presentedTime` when it gives one, and every display-link callback with its length. Optionally reads each frame back (downscaled 4×) and sends scroll, key, scrollbar-drag or hover events to the window at set times. |
| `winguard.m` | Reads the window server's own bounds for the app's windows every 2 ms. Records when the first window shows. Kills the app if any window is anywhere but against the outer edge of the leftmost or rightmost display, or parked past it with at most 40 pt showing. |
| `thumbdiff.c` | Compares frame read-backs: the share of pixels that differ from a reference and from the previous frame. |
| `mkbundle.sh` | Makes the test copy of a bundle: its own bundle id (`com.s1dashu.quietmd.perf-<tag>`), an ad-hoc signature without the hardened runtime (which would refuse the injected library), optionally another tag's binary in it. The code is unchanged. |
| `fixtures.py` | Library templates: empty, 1k and 10k notes in nested folders, one folder of 10k notes, 500 ordinary Markdown notes (`md-500`: seven folders up to three deep, mostly short notes, a tenth of 10–60 KB, English and Chinese titles, 40 with one of 24 pictures), a 3,000-word note, a 100 MB Markdown file. |
| `run.py` | Runs scenarios on one or more builds, writes `runs.jsonl`. |
| `evict.py` | For the cold scenarios: puts the page cache under memory pressure (incompressible allocations, after a `sync`) until the named files are out of it (`mincore`), and reports what of each stayed. No `purge`, which needs root. |
| `control/` | The floor to compare with ([docs/performance/launch-floor.md](../../../docs/performance/launch-floor.md)): `mkcontrol.sh <out> [launch_floor binary]` makes minimal apps with the same window, one frame each: AppKit with a Metal layer, AppKit with a label, SwiftUI, and GPUI (`examples/launch_floor.rs`, built with `cargo build --profile dist --example launch_floor`). `run.py` takes them as `--app` like any build. |
| `summarize.py` | Tables (median, min–max) from `runs.jsonl`. |
| `../suite.py` | The performance gate's scenarios, medians and comparison with the baseline: [docs/performance/gate.md](../../../docs/performance/gate.md). |

## Running it

```sh
P=/path/to/perf          # anywhere outside the repo
python3 tools/perf/launch/fixtures.py $P/fixtures
tools/perf/launch/mkbundle.sh <shipped quiet.md.app> $P/apps/0.2.1.app 0.2.1
tools/perf/launch/mkbundle.sh <shipped quiet.md.app> $P/apps/0.1.14.app 0.1.14 <v0.1.14 dist binary>
python3 tools/perf/launch/run.py --check --fixtures $P/fixtures --out $P/check --app 0.2.1=$P/apps/0.2.1.app
python3 tools/perf/launch/run.py --fixtures $P/fixtures --out $P/results --app 0.2.1=$P/apps/0.2.1.app --runs 5 launch-guides launch-1k
python3 tools/perf/launch/summarize.py $P/results/runs.jsonl
```

A dist binary of another tag: `git archive <tag> | tar -x -C <dir>`, then in it `MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --profile dist --locked --bin quiet_md`, as `scripts/release.sh` does.

## Rules it keeps

- **The user's library and settings are never touched.** Every run uses a copy of a template under `$TMPDIR` as `QUIET_MD_HOME`, which also keeps both versions' per-computer data in `$TMPDIR/quiet-md-local`. Logs go to the run's folder (`QUIET_MD_LOG_DIR`). Preferences in the copy turn off update checks (`auto_update: false`) and telemetry (`QUIET_NO_TELEMETRY`, `DO_NOT_TRACK`).
- **Test windows never show in the middle of the user's screens, and never take focus.**
  - With `QPERF_FRONT` (always set by `run.py`), the injected library pins every titled window's frame, whatever the app asks for (placing, restoring, centring), before it first shows.
  - By default (`--park sliver`) the window sits past the leftmost display's left edge with 24 pt showing, as devtools parks scripted windows.
  - `--park edge` puts the whole window against the outer edge instead: the top right of the rightmost display, or the top left of the leftmost if the window fits only there.
  - Interleaved runs on 0.2.1 (seven each) gave the same launch-to-content either way, within noise: +3, −8 and 0 ms on the guides, 1,000 notes and a note.
  - The window floats over the windows there without the app being activated. A covered window's frames never reach the display.
  - `winguard` checks the window server's real bounds every 2 ms and kills the app if a window is anywhere else; `run.py` then aborts the batch.
  - Run `run.py --check` (one launch) before a batch on a new display setup.
  - Pinning and the guard are on during every measurement, the same for every build.
- **Only test copies are stopped.** `run.py` signals the process it started and nothing else.

## Scenarios

| Scenario | Library | What is timed |
|---|---|---|
| `launch-empty-first` | empty, a fresh copy each run | The first launch: the bundled guides are written into the empty library. |
| `launch-guides` | the same library after its first launch | An ordinary launch of a small library. |
| `launch-1k` | 1,000 notes | An ordinary launch. |
| `open-10k-first` | 10,000 notes, a fresh copy each run | Opening a large library this build has not seen (index, migration). |
| `open-10k` | 10,000 notes, opened before | Opening it again. |
| `launch-flat-10k` | one folder of 10,000 notes | An ordinary launch; the sidebar lists the folder. |
| `open-normal` | a 3,000-word note named on the command line | Opening a document. |
| `open-100mb` | a 100 MB Markdown file named on the command line | Until the text shows. |
| `launch-blank`, `launch-library`, `launch-15k`, `typeable-note`, `mem-*`, `idle-*`, `type-long`, `scroll-long`, `drag-long`, `hover-gallery` | | The gate's: [docs/performance/gate.md](../../../docs/performance/gate.md). |
| `launch-md500` | `md-500` | An ordinary launch of a few hundred plain Markdown notes. |
| `launch-blank-cold`, `launch-md500-cold`, `launch-15k-cold` | the same as without `-cold` | The binary and the library's twenty biggest files out of the page cache first (`evict.py`; the run keeps its report as `evicted`). What a launch after a restart reads from the disk. |
| `launch-blank-new` | empty | The bundle copied afresh before each run: what the system checks in a binary it hasn't seen (≈ 0.5 s before `main` on sida-m1-pro), as the first launch after an update. |
| `respond-100mb` | the same | A scroll every 250 ms from launch: when one first reaches the display within 100 ms. |
| `type-normal` | the 3,000-word note | 40 keystrokes 120 ms apart: key to display. |
| `scroll-normal` | the 3,000-word note | 4 s of wheel events at 250 Hz: frames shown against the display's refreshes. |
| `scroll-list-sidebar` | one folder of 10,000 notes | The same over the sidebar's list. |

"Warm" scenarios open their library once (not counted) before the measured runs. The OS file cache is warm in them; the `-cold` scenarios push the files out of it first (`evict.py`), without `sudo purge`. The pressure pushes out what every app shares too, and a launch right after it took about a second for anything (the AppKit control as well): a cold run waits 25 s for the system to take its own pages back, then checks the app's files are still out (`evicted.settled_pct`). A binary launched many times can stay a third cached whatever the pressure (`run.py` tries four times); compare builds whose `settled_pct` is 0.

## What the numbers mean

- **Window** is when the window server first lists an on-screen window for the process (winguard, 2 ms polling).
- **Frames in a transaction.** GPUI draws a window's first frame inside a Core Animation transaction (`-[CAMetalDrawable present]` after the commit, not `presentDrawable:`), and gets no `presentedTime` for it. qperf counts it too (`tx=1` on its `commit` line); before 2026-12-21 it missed it, so a launch's `first_present_ms` then was its second frame, and results from before are not comparable on it.
- **Shown** (`shown`) is when the window and its first frame are both on screen: the later of the window and the first frame's commit. A transaction's frame goes up with the transaction, so this is when the user first sees the window drawn.
- **First frame** is when the first frame reached the display: Metal's `presentedTime`, or the display link's target time when Metal gives none, which it does not for most frames outside steady animation. While scrolling, where both exist, `presentedTime` came 0–2 refreshes after the target, mostly one (8.3 ms at 120 Hz).
- **Content** (for a transaction's frame, the later of its commit and the window) is the first frame from which every later frame looks like the last one (under 0.3% of pixels differ by more than 32 levels at 1/4 scale: a caret blink, a counter). It is the end of loading as seen on screen.
- Scroll events go straight to the view under the point, as devtools sends them: `-[NSWindow sendEvent:]` drops mouse events for a window that is not key, and the test window must not take focus. Before each one the pointer is moved there, as a real one resting over the window would be.
- **Key to display** is from when the key event was queued for the main thread to the first frame that changed after it ran. A busy main thread delays the event as it would a real one.
- **Scrolling**:
  - *Refreshes* are the display's refreshes during the 4 s.
  - *Frames shown* are frames with a `presentedTime` in that time.
  - *Refreshes missed* add up the gaps between shown frames, counted in refreshes, minus one per gap.
  - *Rendered, never shown* are frames the app drew that never reached the display.
- **Launch marks**: every run sets `QUIET_PERF_MARKS`; a build that has them (`fdl_core::perf`) writes where its start-up went, and the results carry them as `marks` and `spans` (ms since exec).
- **Footprint** is the macOS physical footprint at the end of the run (`proc_pid_rusage`); **peak** is the lifetime maximum. **Idle CPU** is CPU time over the run's last 3 s, divided by wall time (100% = one core).
- **A covered window draws nothing.** Behind a lock screen (the Mac locks itself at night), macOS counts every window as covered, and GPUI then draws no frames. Such a run still has window, CPU, memory and `meta_written` numbers, but no frame timings: run.py marks it `occluded` and warns. Frame timings need an unlocked screen.
- `meta_written`: the time of the run's last metadata write, from the files' times. A first open ends by writing every note's shard.
- Pinned windows never animate in (`NSWindowAnimationBehaviorNone`). The window server counts the scaled stand-in of the open animation as a window of its own, and winguard would kill the app for it.
- Frame read-backs (on for timing runs: `framebufferOnly` off and one blit per frame) and the guard cost a little GPU and CPU time, the same for every build. Scroll runs read nothing back. Each read-back takes a full-size buffer (16 MB at 2560×1600). Metal keeps the memory of freed ones in the app's graphics footprint, more of it in a build that draws more frames: 0.2.1 on 1,000 notes ended at 267 MiB with read-backs and 198 MiB without, 0.1.14 at 105–107 either way. So memory is recorded only from runs with `--capture 0` (`footprint_mib`, `peak_mib`); runs with read-backs record `footprint_mib_with_readback`, which the tables leave out.
