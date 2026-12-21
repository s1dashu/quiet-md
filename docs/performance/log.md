# Performance log

One line per round of work on a metric of [goals.md](goals.md): newest last. Numbers as the suite
reports them (sida-m1-pro, a shipped build, medians of runs).

| Date | Metric | Before | After | Commit | Who |
|---|---|---|---|---|---|
| 2026-12-21 | 1 Launch (15,000 notes): first frame on the display | 866 ms | 390 ms | 70dda1ac, 97f38e35, 1afec644 | Performance |
| 2026-12-21 | 1 Launch (15,000 notes): content | 866 ms | 684 ms | 70dda1ac, 97f38e35, 1afec644 | Performance |
| 2026-12-21 | 8 Idle: wake-ups a second (guides / 15,000) | 3.17 / 3.32 | 0.84 / 1.06 | 9f20f3bf | Performance |
| 2026-12-21 | 8 Idle: CPU (guides / 15,000) | 0.13 / 0.19 % | 0.05 / 0.12 % | 9f20f3bf | Performance |
| 2026-12-21 | 2 Input latency: a key to its frame, 3 MB Markdown note (P50 / P95) | 653 / 1031 ms | 14 / 250 ms | 97bcfb9d | Performance |
| 2026-12-21 | 2 Input latency: a key to its frame, normal note (P95) | 47 ms | 26 ms | 97bcfb9d | Performance |
| 2026-12-21 | 6 Hangs: keys waiting over 250 ms, 3 MB note (of 100) | 35 | 4 | 97bcfb9d | Performance |
| 2026-12-21 | 4 Memory: five Mermaid diagrams, their note closed 5 s in, at 50 s | 137 MiB | 109 MiB | 14f0557b | Performance |
| 2026-12-21 | 2 Input latency: a key to its frame, 3 MB Markdown note (P50 / P95) | 14 / 247 ms | 2.4 / 23 ms | 6c23e61b | Performance |
| 2026-12-21 | 6 Hangs: keys waiting over 250 ms, 3 MB note (of 100) | 4 | 0 | 6c23e61b | Performance |
| 2026-12-21 | 1 Launch: 500 Markdown notes, content (warm) | 415–422 ms | 375–391 ms | 4fe7ecec | Performance |
| 2026-12-21 | 1 Launch: the floor measured (minimal AppKit, SwiftUI and GPUI apps), cold runs added; blank / 500 notes / 15,000, warm and cold: [launch-floor.md](launch-floor.md) | — | — | f811eb92, 7aa8b6e5 | Performance |
| 2026-12-21 | 7b A 50 MB Markdown file: its text on screen | 1,902 ms | 1,575 ms | 6698d229 | Performance |
| 2026-12-21 | 1 Launch: other apps timed the same way (TextEdit, Notes, Sublime Text, Typora; blank and a 50 MB file); a window shows no earlier than ~240 ms here: [launch-floor.md](launch-floor.md) | — | — | b6707732 | Performance |
| 2026-12-21 | 7b A 50 MB Markdown file: its text on screen (opened from its first part) | 1,329 ms | 472 ms | 8bd8d75a | Performance |
