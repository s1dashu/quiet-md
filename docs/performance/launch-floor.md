# How fast can Quiet launch? (2026-12-21)

Metric 1 of [goals.md](goals.md), worked out for three libraries: none (the blank window), a few
hundred ordinary Markdown notes (`md-500`), and 15,000 notes. For each: where it is, how low it
could go on this machine, and the target that follows. All on sida-m1-pro (M1 Pro, 16 GB,
120 Hz), shipped (`dist`) builds, medians of 5–7 runs, ms since exec. Run to run, the medians of
one build move by about ±10 ms.

## What is measured

- **Shown**: the window on screen with its first frame (`shown` in tools/perf/launch/README.md).
  GPUI draws a window's first frame in a Core Animation transaction; qperf missed it until today,
  so the gate's earlier `first_present_ms` was the second frame, 30–40 ms later.
- **Content**: the first frame after which nothing changes (for the 500 notes, the folder page's
  cards with their pictures; for 15,000, the sidebar and page once the listing is in).
- **Warm**: the library opened once before, everything in the page cache. **Cold**: the binary
  and the library's biggest files pushed out of the page cache first (`evict.py`), as after a
  restart. `purge` needs root, which the machine doesn't give.

## The floor: minimal apps on the same machine

Each control opens one 1280 × 800 window and draws one frame (tools/perf/launch/control/):

| Control | Shown, warm | Shown, cold |
|---|---|---|
| AppKit window with a Metal layer, one white frame | 234 | 213 |
| AppKit window with a label | 237 | — |
| SwiftUI `WindowGroup` with a `Text` | 260 | — |
| GPUI: a window with one `div` and "Hello" (`examples/launch_floor.rs`) | 241 | 267 |
| **Quiet, blank library** | **273** | **325** |

The window server shows a window 15–40 ms after its first frame is committed, whatever draws it.
An app built on GPUI cannot be shown before about 240 ms warm, 265 cold, without changing GPUI's
or AppKit's own start-up. (Cold medians of 4 move more than warm ones: the GPUI control's ran from 219
to 432.)

### Can a window show earlier than that?

A third control, `early`, makes the same window and hands its frame to the GPU in `main`, before
the app runs (before `finishLaunching`). Its frame is committed at 161 ms, 47 ms before `metal`'s,
and the window still shows at 244 against `metal`'s 243 (10 runs each). The window server doesn't show the window
until AppKit has finished launching, whatever the app draws before. On this machine, then, **no
AppKit app's window is on screen before about 240 ms from exec**, and the earliest any frame can
be ready is about 160. A target of 150 ms for the window on screen is under that floor. Quiet can
come down to it (≈ 240), not below it.

## Other apps, timed the same way

tools/perf/launch/other.py times any app from outside, with nothing injected (appwatch.m): launched
through Launch Services as a double-click is, from the exec the kernel records to the window on
screen (the window server), to the first capture of it that isn't a flat colour, and to the capture
from which nothing changes (which includes the window's opening animation, about 200 ms). Warm,
medians of 10 (2026-12-21, sida-m1-pro). The same apps opening a 50 MB Markdown file (`md-50mb`,
medians of 5), and cold (the app's binary and biggest files out of the page cache, medians of 4):

| App | Window, empty | Settled, empty | Window, cold | 50 MB: window | 50 MB: settled | 50 MB: memory |
|---|---|---|---|---|---|---|
| AppKit + Metal control | 248 | 552 | 376 | | | |
| AppKit label control | 261 | 556 | | | | |
| SwiftUI control | 275 | 585 | | | | |
| GPUI control | 285 | 617 | | | | |
| **Quiet** (a blank library) | **327** | **654** | **454** | **332** | **1,619** | **725 MiB** |
| TextEdit 1.21 | 417 | 661 | 853 | 695 | 1,004 | 245 MiB |
| Notes 4.13 | 460 | 606 | | | | |
| Typora 1.14.18 | 448 | 2,538 | 1,091 | 636 | 4,308 | 646 MiB |
| Sublime Text 4215 | 499 | 757 | 793 | 513 | 1,975 | 296 MiB |

Launched through Launch Services, Quiet's window shows ≈ 55 ms later than run.py's exec-and-inject
measure gives (273): both are kept, each compared only with itself. VS Code 1.132 and ZCode 3.11 are
not in the table yet: Code read the `-ApplePersistenceIgnoreState` argument as `--status` and quit
(fixed in other.py, to be run again). iA's published figures (M2 Air, from screen recordings;
industry-metrics.md) are lower for every app they share with this table: Sublime Text 0.32 s,
TextEdit 0.35, Notes 0.42, Typora 0.63. They time from a different start and on another machine, so
the two sets aren't comparable figure for figure, only in their order.

## The blank library, step by step

Warm, from the launch marks (`QUIET_PERF_MARKS`) and a sampling profile of the main thread
(`run.py --profile`, read with `profile.py`):

| Step | Now | Could be | How | Cost |
|---|---|---|---|---|
| exec → `main` | 48 | ≈ 35 | dyld loads and fixes up a 58 MB binary (the controls: 28–30). Fewer frameworks linked, fewer relocations. | Small gain, hard to get; not planned |
| `main` → GPUI's `launch` callback | 97 | ≈ 75 | AppKit's own start (LaunchServices check-in ≈ 19, screens ≈ 29, preferences), and GPUI reading the keyboard layout (`MacKeyboardLayout::new`, ≈ 22) before the app runs. The layout could be read on first use. | A GPUI patch; the first key pays the ≈ 20 ms instead |
| `launch` → `started` | 9 | ≈ 5 | App setup; the menus (≈ 4) could be built after the first frame | The menu bar fills a frame later |
| `started` → `render.first` | 65 | ≈ 55 | `NSWindow` itself is 43–53 (the controls pay it too); the workspace ≈ 15 | Little left |
| `render.first` → first commit | 29 | ≈ 20 | Layout and paint, then AppKit's titlebar layout in the transaction | — |
| commit → shown | 17 | 17 | The window server | — |
| **Shown** | **273** | **≈ 240** | | |

What can be had without touching AppKit is about 30 ms, which takes Quiet to the GPUI control's
241. Reading the keyboard layout on first use would take GPUI itself under that, by ≈ 20 ms.

Cold adds ≈ 50 ms to Quiet's blank window and ≈ 25 to the GPUI control's: pages of the binary read
back from the disk. Measured right after the memory pressure that empties the cache, everything
took about a second, the AppKit control too (323–358): the pressure also pushes out what every app
shares. So a cold run now waits 25 s after it, until the system has its own pages back, and checks
that the app's files are still out. An order file (the code start-up runs, laid out together) is the known
remedy; not measured yet. **The first launch after an update** is the outlier: a binary the system
hasn't seen took ≈ 830 ms to show (AppKit + Metal control: 325). Before `main`, the system checks
the new 58 MB binary. Releases are notarized and these test copies are signed ad hoc, so this
still has to be measured on a release.

## 500 ordinary Markdown notes

`md-500`: seven folders, two to four subfolders each, a few three deep; mostly short notes
(median ≈ 1.6 KB), a tenth of 10–60 KB; English and Chinese titles; 40 notes with one of 24
pictures (≈ 52 MB). It opens on its folder page of cards.

| Build | Shown | Content |
|---|---|---|
| main before (a5) | 292–299 | 415–422 |
| + the page doesn't wait for the picture scan (a6) | 352–362 | 409–412 |
| + glyphs rasterized ahead, in parallel (a7) | 324–346 | 375–391 |

- Before, the folder page drew nothing until the background scan for pictures came in (whether
  the page is a picture wall), so the window came up with a heading and no cards. Now the folder's
  own listing (at most 4,096 names) decides at once when it shows the page isn't a picture wall,
  and the first frame has its cards. The window comes up later (the frame has more to draw), but
  with its content.
- The cards' first frame rasterized its glyphs one at a time on the main thread (≈ 25 ms in
  CoreGraphics). GPUI patch 0134 collects them in the prepaint and rasterizes the missing ones on
  up to eight threads before the paint. Pixels are identical (hover and scroll scripts, mid-hover
  included, with the fixed clock).
- Tried and dropped: resolving the last launch's fonts on a thread at start. A profile put 60 ms of
  the first frame in font lookups, but that was the font server's cache cold. Warm, the five faces
  take 7 ms, and the thread held the text system's lock while the app registered its bundled fonts.

**Floor**: the blank floor plus the listing (≈ 12 ms) and a frame of cards (≈ 25 ms with the glyphs
in parallel), with the card pictures decoded in step with the window rather than after: ≈ 290.

## 15,000 notes

| | Shown | Content | Listed |
|---|---|---|---|
| main (a5) | 355 | 651–672 | 580 |

Content waits for the listing. It starts when the window does (≈ 250) and runs on one thread for
≈ 330 ms. Before it, opening the library's top folders (`opening.tops`: the index opened) takes
136 ms on its own thread, of which the main thread waits 45. **Floor**: listing from `main` on, on
the cores there are (eight performance cores), ≈ 400 for content.

## Summary

| Library | Now (warm) | Floor | Target | Cold now |
|---|---|---|---|---|
| Blank | shown 273 | ≈ 240 (GPUI control 241) | 250 | 325 (GPUI control 267); target 300 |
| 500 notes | shown 324–346, content 375–391 (from 415–422) | content ≈ 290 | content 320 | shown 388, content 438; target 360 |
| 15,000 notes | shown 355, content 651–672 | content ≈ 400 | content 450 | shown 407, content 708; target 500 |

Next, in order: the 15,000-note listing started early and spread over the cores (content −200);
the 500-note pictures decoded before the first frame asks for them (content −50); GPUI's keyboard
layout read on first use (all three −20); an order file for the cold launches.
