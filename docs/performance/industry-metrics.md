# What the industry measures

Which performance metrics the teams behind comparable apps say in public that they track, so Quiet's
goals ([goals.md](goals.md)) follow what users and the industry care about rather than what we
guessed. Surveyed 2026-12-21: Notion, Obsidian, Bear, Craft, Google Docs, Zed, VS Code, plus Linear,
Figma, Slack's desktop app, Chromium's Web Vitals and Apple's Xcode Organizer / MetricKit.

Only what the cited page itself says is given as a fact; every figure below was read on the page
linked next to it. Figures that were found only second-hand are listed at the end and not used.
Published figures are the vendors' own, measured their way, mostly as improvements rather than
absolute values: they are context, not targets. Quiet's targets are in goals.md, set separately.

## The ten metrics

Ranked by how many of these teams track them in public and how directly they shape a notes app.

| # | Metric | What is measured | Who tracks it in public |
|---|---|---|---|
| 1 | Launch time | From the launch to the first frame and to usable content; cold and warm launches apart | VS Code, Obsidian, Zed, Linear, Slack, Apple |
| 2 | Input latency | From a key press (or click) to its effect on the display | Zed, VS Code, Web Vitals (INP), Apple |
| 3 | Frame time and hitches | Each frame's work during scrolling, dragging and animation; time lost to late frames | Zed, Obsidian, Apple |
| 4 | Memory | Resident footprint at rest, with a big workspace, peak, and after a long session | VS Code, Zed, Linear, Slack, Obsidian, Apple |
| 5 | Opening and switching documents | From a click on a page to its content drawn | Notion, Figma, Slack, VS Code, Web Vitals (LCP) |
| 6 | Hangs | Main thread unresponsive past a threshold, how often and how long | Apple, VS Code |
| 7 | Scale | Large documents and large libraries: opening, editing, renaming, listing | VS Code, Bear, Obsidian, Zed |
| 8 | CPU and energy | CPU at rest and in use, redraws and wake-ups while nothing changes, disk writes | Zed, VS Code, Apple |
| 9 | Search and database queries | From typing a query (quick find, a filter) to the results drawn | Notion, Obsidian |
| 10 | Visual stability | Content that moves or flickers after it is first shown (late images, diagrams, cards) | Web Vitals (CLS), Obsidian, Google Docs |

### 1. Launch time

- **How it is measured.** VS Code has a Startup Performance view and `code --prof-startup` ([wiki](https://github.com/microsoft/vscode/wiki/Performance-Issues)). Obsidian 1.7.4 added a settings screen with the total app load time ([changelog, 2024-10-16](https://obsidian.md/changelog/2024-10-16-desktop-v1.7.4/)). Apple's MetricKit reports launch time to the first draw from the field ([MXAppLaunchMetric](https://developer.apple.com/documentation/metrickit/mxapplaunchmetric)).
- **Published figures.** Zed's comparison page claims "<1s startup", with no method given ([zed.dev/compare/vscode](https://zed.dev/compare/vscode), updated 2026-05-01). Linear, on pre-warmed clients of a workspace with about 4,000 issues: active issues 59 % faster on Safari, 40–50 % on other browsers and the desktop app ([changelog, 2021-03-31](https://linear.app/changelog/2021-03-31-startup-performance-improvements)).

- **Editors timed side by side.** iA's comparison of writing apps ([ia.net/topics/the-fastest-markdown-editor](https://ia.net/topics/the-fastest-markdown-editor), 2026-11-24; the vendor's own test): a MacBook Air (M2, 16 GB) on macOS 27.2, times read from 60 fps screen recordings (±17 ms), four launches to warm up and the median of the next five. Launch, in seconds: iA Writer 0.25 (1.0: 0.23), Stickies 0.27, Zed 0.30, Sublime Text 0.32, TextEdit 0.35, Notes 0.42, BBEdit 0.52, Typora 0.63, Obsidian 0.72, Bear 0.77, Word 0.85, Scrivener 1.02, Pages 1.03, VS Code 1.45, Notion 1.65. The page doesn't say which frame ends a launch.
- **Measured here** (2026-12-21, sida-m1-pro, the same way for every app: launched through Launch Services, timed from the exec the kernel records to the window on screen and to its pixels settling; tools/perf/launch/other.py): see [launch-floor.md](launch-floor.md).

### 2. Input latency

- **Definitions.** Zed measures the median from a key press to pixels on the screen. Web Vitals' INP takes clicks, taps and key presses (not scrolling or hovering) from input to the next paint, at the 75th percentile: good at most 200 ms, poor above 500 ms ([web.dev/articles/inp](https://web.dev/articles/inp), updated 2025-09-02). Apple: a delay under 100 ms in a discrete interaction is rarely noticeable ([Understanding hangs](https://developer.apple.com/documentation/xcode/understanding-hangs-in-your-app)).
- **Published figures.** Zed, on a 120 Hz ProMotion display, moved from CAMetalDisplayLink to CADisplayLink. Median key-to-pixels latency fell from about 47.5 ms to about 24–26 ms ([This Month in GPUI, 2026-12-17](https://zed.dev/blog/this-month-in-gpui-2026-11)). Its comparison page says "<10ms typing latency" without a method. The two are different measures: the 24–26 ms includes the display pipeline. Quiet's own number is from the key to the frame handed to the GPU, so it sits between them.

### 3. Frame time and hitches

- **Definitions.** Apple's hitch rate is milliseconds of pause per second of animation (ms/s). Its grades: at most 10 ms/s good, 25 warning, 50 critical, above 50 needs immediate attention. A 120 Hz display updates every 8.3 ms ([Understanding hitches](https://developer.apple.com/documentation/xcode/understanding-hitches-in-your-app)). Main-thread work for a screen update under 5 ms is usually ready in time ([Improving app responsiveness](https://developer.apple.com/documentation/xcode/improving-app-responsiveness)).
- **Published figures.** Zed (GPUI) reported frame times consistently under 4 ms. It keeps drawing frames for one second after the last input so ProMotion doesn't drop the refresh rate ([120 FPS, 2024-02-07](https://zed.dev/blog/120fps)). Later it cut the draw batches per frame at startup from 20 to 4 ([2026-12-17](https://zed.dev/blog/this-month-in-gpui-2026-11)). Obsidian 1.7.4 removed a canvas flicker as cards enter and leave the viewport ([changelog](https://obsidian.md/changelog/2024-10-16-desktop-v1.7.4/)).

### 4. Memory

- **How it is measured.** VS Code: Process Explorer and `code --status` ([wiki](https://github.com/microsoft/vscode/wiki/Performance-Issues)). Apple's MetricKit: peak memory and the average while suspended ([MXMemoryMetric](https://developer.apple.com/documentation/metrickit/mxmemorymetric)). Quiet uses `footprint`, the same figure as Activity Monitor.
- **Published figures.** Zed's comparison page: "~600MB RAM", against VS Code's "3-4GB+" ([zed.dev/compare/vscode](https://zed.dev/compare/vscode)). Linear: memory "70-80% more efficient" ([changelog, 2021-03-31](https://linear.app/changelog/2021-03-31-startup-performance-improvements)).

### 5. Opening and switching documents

- **How it is measured.** Notion tracks initial page loads and navigation between pages in the field, desktop and web. In 2021 it moved desktop caching to SQLite: initial page loads "50% faster for most users", navigating between pages "also 50% faster" ([Notion blog, 2021-04-21](https://www.notion.com/blog/faster-page-load-navigation)). The web's LCP is the largest content drawn ([web.dev/articles/lcp](https://web.dev/articles/lcp)).

### 6. Hangs

- **Definition.** Apple: most of its tools start reporting when the main run loop is unresponsive for more than 250 ms. Xcode Organizer reports the hang rate as seconds per hour ([Understanding hangs](https://developer.apple.com/documentation/xcode/understanding-hangs-in-your-app)). No vendor here publishes its own hang rate.

### 7. Scale

- **How it is measured.** VS Code benchmarked its text buffer on 54 MB and 184 MB files of 3 million lines. It timed opening, 1,000 random edits, 1,000 sequential inserts and memory ([Text buffer reimplementation, 2018-03-23](https://code.visualstudio.com/blogs/2018/03/23/text-buffer-reimplementation)). Bear 2 lists "instant performance even with incredibly long texts" among its goals and gives one figure: Moby Dick (206,052 words) opens in 55 ms ([Bear blog, 2023-08-03](https://blog.bear.app/2023/08/behind-the-scenes-of-the-journey-to-bear-2/)). Obsidian 1.7.4: renaming files is faster in large vaults ([changelog](https://obsidian.md/changelog/2024-10-16-desktop-v1.7.4/)).

- **A big Markdown file, side by side.** The same iA comparison opens the Bible, about 4.5 MB of Markdown, in seconds: iA Writer 0.32, Stickies 0.40, Zed 0.45, TextEdit 0.52, Obsidian 0.62, BBEdit 0.78, Sublime Text 0.80, Scrivener 1.05, VS Code 1.43, Pages 1.97, Word 4.55, iA Writer 1.0 6.78, Notes 7.55, Bear 8.30, Ulysses 13.70; Typora, Craft and Google Docs failed.

### 8. CPU and energy

- **How it is measured.** Zed keeps presenting frames only for a second after input, then lets the display slow down ([120 FPS](https://zed.dev/blog/120fps)). Apple's MetricKit: cumulative CPU time and instructions ([MXCPUMetric](https://developer.apple.com/documentation/metrickit/mxcpumetric)), logical disk writes ([MXDiskIOMetric](https://developer.apple.com/documentation/metrickit/mxdiskiometric)). No absolute figures are published.

### 9. Search and database queries

- Notion named search and database performance as the team's next focus after page loads ([2021-04-21](https://www.notion.com/blog/faster-page-load-navigation)). No figures are published.

### 10. Visual stability

- Web Vitals' CLS scores unexpected moves of visible content: good at most 0.1, poor above 0.25, at the 75th percentile ([web.dev/articles/cls](https://web.dev/articles/cls)). In a desktop app the equivalent is content that jumps once it has been drawn: an image, a diagram or a list landing late and pushing text down, or cards flickering in and out.

## Not used: found only second-hand

- Linear's "every interaction under 50 ms": quoted widely in third-party articles, not found on linear.app.
- Craft's "documents open 2.3× faster" and its memory figures: from Reddit; Craft's release notes didn't render for the survey.
- Figma's memory limits: its help page didn't render for the survey.
- Bear's memory use (230–350 MB, over 1 GB with big tables): users' measurements on forums.
- Google Docs: the move to canvas rendering was announced for performance and consistency ([Workspace Updates, 2021-05](https://workspaceupdates.googleblog.com/2021/05/Google-Docs-Canvas-Based-Rendering-Update.html)), with no figures.
- Apple Notes and Pages, Microsoft Word: no engineering publications on their performance found.
