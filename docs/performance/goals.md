# Performance goals

Ten long-term metrics, the ones the teams behind comparable apps track in public (why these ten,
and how the industry measures each: [industry-metrics.md](industry-metrics.md)). Each round of
work on one of them adds a line to [log.md](log.md). The nightly gate ([gate.md](gate.md)) keeps
what has been reached from slipping back; this page says where to go.

**The targets below are proposals awaiting the maintainer's decision** (2026-12-21). Until then,
work toward them, but don't present them as settled.

## Summary

"Now" is the latest measurement: update it, and log.md, whenever it changes. Status: ✅ met,
⚠️ short of it, ❌ far off (more than twice the target), ❔ not measured yet.

All on sida-m1-pro (M1 Pro, 16 GB, 120 Hz), a shipped (`dist`) build, the suite's median of runs;
P95 within a run where a metric says so. "Now" was measured 2026-12-21: main at 70e33fbb with the launch and idle changes after it (log.md).

| # | Metric | Target (proposed) | Now | Status | Owner |
|---|---|---|---|---|---|
| 1 | Launch: exec to the window shown with its first frame, and to content | **blank: shown ≤ 150 ms, warm (the maintainer, 2026-12-21)**; a few hundred Markdown notes: content ≤ 150 ms too, or how far off and why; 15,000: content ≤ 450 ms (proposed); cold: 300, 360, 500 (proposed) | warm: blank 273; 500 notes content 375–391; 15,000 content 651–672; cold: 325, 438, 708 | ❌ | Performance, storage |
| 2 | Input latency: a key to its frame handed to the GPU | P95 ≤ 16 ms in a normal note, ≤ 33 ms in a 3 MB one; the first key ≤ 600 ms after exec, none lost | normal note P95 17–26 ms (run to run); 3 MB note P50 2.4, P95 23 ms; first key 409 ms, 2 lost | ⚠️ | Editor, storage |
| 3 | Frames and hitches while scrolling, dragging, hovering | main-thread work P95 ≤ 5 ms, ≤ 1 % of frames over 8.3 ms; hitch rate ≤ 10 ms/s | P95 scroll 6.8, drag 8.3, hover 12.8 ms; over 8.3 ms 2.4 %, 4.6 %, 96 %; hitch 7.7, 9.4, 109 ms/s | ❌ | Desktop UI, editor |
| 4 | Memory (footprint) | blank ≤ 70 MiB, guides ≤ 100, 15,000 notes ≤ 250, photos ≤ 100; peak ≤ 1.3 × the settled value | blank 62, guides 93, 15,000 302, photos 86 MiB; peak 1.29 × (15,000) | ⚠️ | Performance, storage |
| 5 | Opening a document: a click to its content drawn | P95 ≤ 100 ms for a note, ≤ 300 ms to the last of five Mermaid diagrams | five diagrams: 295 ms from exec; a click on a page not measured | ⚠️ | Editor, rich blocks |
| 6 | Hangs: the main thread busy over 250 ms | 0 in every scenario | 0 in every input scenario; stalls while no input arrives not measured yet | ⚠️ | Every module |
| 7 | Scale: a 15,000-note library, a 3 MB note | listed ≤ 1 s after exec; typing in a 3 MB note as in 2 and 3 | listed 582 ms; typing as in 2 | ⚠️ | Storage, editor |
| 7b | A 50 MB Markdown file (the maintainer asked for it to be pushed hard, 2026-12-21; targets set by the coordinator) | first, above all: opened to its first screen drawn ≤ 250 ms, typeable then; scrollable to the end (scrollbar right, no blank when dragged to the bottom) ≤ 1 s, no frame over 250 ms meanwhile; typing P95 ≤ 16 ms, scrolling without dropped frames, saving off the typing; memory settled ≤ 4 × the file (≤ 200 MB), peak ≤ 6 × | first screen 472 ms (read whole, its first 256 KB parsed and shown, the rest parsed meanwhile and put in ~1 s later, ~600 ms on the main thread then); typing during the load waits ~4 s; afterwards input→frame p95 26 ms; scrollbar drag at 60 of 120 fps; settled 1,149 MiB, peak 1,869; a save after typing 9–18 s (sida-m1-pro, a7). Sublime 1,975 ms / 296 MiB, TextEdit 1,004 / 245, Typora 4,308 / 646 (launch-floor.md) | ❌ | Editor, storage |
| 8 | Idle: CPU, wake-ups and frames with nothing to do | CPU ≤ 0.1 %, ≤ 1 wake-up a second, 0 frames | 0.05 % CPU, 0.84 wake-ups a second (guides), 0.12 % and 1.06 (15,000); 0 frames | ⚠️ | Performance |
| 9 | Search: a query typed to its results drawn | P95 ≤ 100 ms on 15,000 notes | not measured | ❔ | Desktop UI, storage |
| 10 | Visual stability: content that moves after it is first drawn | no shift after content is settled (images, diagrams, cards land in a reserved box) | not measured | ❔ | Editor, rich blocks, desktop UI |

## How each is measured

The same rules throughout: medians of the suite's runs, P95 within a run; a shipped build; the
machine, commit and data written down. Memory is `footprint` (Activity Monitor's figure).
`suite.py run` measures, `suite.py summary` prints the medians, `suite.py gate` compares with
[tools/perf/baseline.json](../../tools/perf/baseline.json). All of it runs on the UI machine
through `scripts/remote-ui.sh` ([gate.md](gate.md)).

| # | Scenario and metric (`suite.py summary`) | Missing |
|---|---|---|
| 1 | `launch-blank`, `launch-md500`, `launch-library`, `launch-15k` and their `-cold` runs (`run.py`): `shown_ms`, `content_ms`; the floor apps in tools/perf/launch/control/; where it went: `mark.*`, `span.*`, and `run.py --profile` with tools/perf/launch/profile.py | `launch-md500` and the cold runs in the gate's set: **to add** |
| 2 | `type-normal` (a 3,000-word note) and `type-long` (3 MB): `input_to_frame.p95_ms`; `typeable-note`: `typeable_ms`, `keys_lost` | — |
| 3 | `scroll-long`, `drag-long`, `hover-gallery`: `frame.p95_ms`, `frame.over_8ms_pct`, `frame.hitch_ms_per_s` | — |
| 4 | `mem-blank`, `mem-library`, `mem-15k`, `mem-photos`, `mem-mermaid` and `mem-mermaid-closed` (five diagrams, their note closed): `footprint_mib`, `peak_mib`, `mem.*_mib` by category | memory after a long session: **to add** |
| 5 | `mermaid-open`: `last_landed_ms`; a note opened from the command line: `typeable-note` | a click on a page in the sidebar to its content: **to add** (`open-page`) |
| 6 | every input scenario: `input_wait.hangs` (inputs the main thread took more than 250 ms to take up) and `frame.hangs` (frames whose work passed 250 ms) | stalls while no input arrives: **to add** (a main-thread watchdog in qperf) |
| 7 | `launch-15k`: `mark.listed_ms`; `type-long`, `scroll-long` on the 3 MB note | renaming and moving in a big library: **to add** |
| 7b | `open-50mb` (`md-50mb`: 50 MB of ordinary notes, headings, lists, code, tables, long paragraphs, opened on the command line); other apps on the same file: tools/perf/launch/other.py `--file` | first screen; `typeable-50mb` (typing from 100 ms), `type-50mb` (after the load), `drag-50mb` (the scrollbar to the end), `mem-50mb` (settled and peak) |
| 8 | `idle-15k`, `idle-library`: `idle.cpu_pct`, `idle.wakeups_per_s`, `idle.frames_per_s`, `idle.ticks_per_s` | — |
| 9 | `search-15k`: ⌘J, then a query typed a key every 300 ms on 15,000 notes: `input_to_frame.p95_ms` (each key's frame carries its results) | search in a note's text (⌘F): **to add** |
| 10 | — | screenshots each frame from first content to settled, compared: **to add** |

## The loop (for whoever picks one up)

1. **Pick one.** The worst status among the highest in the summary. Read log.md's last lines first, so two people don't take the same one.
2. **Measure the baseline** on current main, as "How each is measured" says. With no tool for it yet, write the tool first (into `tools/perf/`, documented in gate.md or its README).
3. **Find where the time goes**: the launch marks, `run.py --profile` (a sampling profile from inside the app, named by `profile.py`), the frame log. Profile; don't guess.
4. **Change** only what this metric needs. Never trade another metric for it: no animation is switched off for frames, nothing visible changes without a pixel-for-pixel `tools/harness/compare.py` (mid-animation frames included). Animations run on the wall clock, so a mid-animation shot differs between two runs of the same build: compare the build with itself too, and read a difference no larger than that one's as timing (a fixed animation clock for the harness is **to add**).
5. **Measure again** under the same conditions, at least as many runs as the suite's set. Check the other nine where the change could reach them.
6. **Record** a line in log.md (date, metric, before, after, commit, who), and update the summary's "Now" and "Status".
7. **Merge** with the before and after in the commit message; after it lands, `suite.py gate --update` moves the baseline so the gate holds the gain.

Don't change how a metric is measured to make it look better. A change of method is written here with
its reason, and the maintainer agrees to it first.

## Changing a target

The maintainer sets the targets. To propose another, write the proposal and its reason in the
review document of the round, and change this page once it is agreed.
