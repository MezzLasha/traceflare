# Decisions log

One entry per decision the repo documents, oldest first. Each names its source. Dates are the date of the
source document or commit. Nothing here is new; add an entry when a decision is recorded in the repo or
agreed with the maintainer, and say where. "Design" below means
[`docs/design/2026-11-18-traceflare-design.md`](../design/2026-11-18-traceflare-design.md).

| Date | Decision | Source |
| --- | --- | --- |
| 2026-11-18 | Native desktop app in Rust for macOS, Windows and Linux. | Design §1, §7 |
| 2026-11-18 | UI framework is GPUI. egui, Tauri, Iced, Slint, Makepad and Xilem were rejected or dropped. | Design §6.1 |
| 2026-11-18 | Capture by attaching to the VM service with zero setup, plus an optional in-app probe package. | Design §6.2 |
| 2026-11-18 | Main layout is a sidebar of separate tools (layout B) with four additions: back and forward history, a shared time range, a Timeline page, cross-links. | Design §6.3, §8.2 |
| 2026-11-18 | Coding agents get findings over a read-only MCP server. No own AI layer, no duplicate of the Dart MCP server. | Design §7, §14.7 |
| 2026-11-18 | Apache-2.0 for the app, BSD-3-Clause for the future probe. Zed's GPL-3.0 crates are never copied. | Design §12.1, §14.13 |
| 2026-11-18 | No telemetry and no servers of our own. Crash reports would go through a pre-filled GitHub issue the user submits. | Design §4, §12.2, §14.8 |
| 2026-11-18 | Bundle Inter and JetBrains Mono instead of system fonts. | Design §14.1 |
| 2026-11-18 | Flutter web and release-mode apps are out of v1. | Design §3, §14.3 |
| 2026-11-18 | Supported Flutter is the current stable plus the three before it. | Design §5.3, §14.10 |
| 2026-11-18 | BLoC and Riverpod adapters come first; Provider later. | Design §14.2 |
| 2026-11-18 | One connected app per window; a full restart continues the session as a new run. | Design §8.1, §14.4, §14.12 |
| 2026-11-18 | "Trace widget builds" is off by default because of its overhead. | Design §14.6 |
| 2026-11-18 | HTTP bodies are copied into the session at up to 1 MB each and 200 MB in total. | Design §14.11 |
| 2026-11-18 | `gpui-kit` is pinned exactly (`=0.10.0`) and upgraded only on purpose. This settled the earlier plan to pin a git revision. | Design §6.1, §9.4, §15; `Cargo.toml` |
| 2026-11-18 | Dependency licences are checked in CI against an allow list. MPL-2.0 only for `dwrote`, `option-ext`, `cbindgen`; a new MPL crate needs a decision. | `deny.toml`; commit `1ede044`; design §12.1 |
| 2026-11-19 | Absolute performance budget tests only report on hosted CI runners; `TRACEFLARE_BUDGETS=strict` enforces them on a reference machine. | `ci.yml` comment; commit `5b09beb` |
| 2026-11-21 | A click on a Timeline lane opens its target on mouse-up; a double-click clears the range only on the Timeline ruler and the session strip. | [m3-review.md](../milestones/m3-review.md), ruling R22 |
| 2026-11-22 | Apps opened without the Flutter tool are found from device logs, on by default in Settings. A log-found app waits 3 s before first contact. Only loopback addresses from logs are used. The iPhone watcher waits on a spike. | [device-log design](../design/2026-11-22-device-log-discovery-design.md) §6.4, §10 |
| 2026-11-23 | Repository prepared for open source: README, CONTRIBUTING, SECURITY, Code of Conduct, issue forms and a PR template. | Commit `2e83fbc` |
| 2026-11-25 | Heap snapshots are taken only on request. Chart colours come from existing tokens, with text labels; M4 added no tokens. | [m4-review.md](../milestones/m4-review.md), calls 1 and 15 |
| 2026-12-15 | A `v*` tag builds all three platforms and creates a draft pre-release; a manual run is a dry run. The release workflow has no `pull_request` trigger. macOS ships as a notarized universal DMG; Windows as an unsigned zip; Linux as a tar.gz. | [release-builds design](../design/2026-12-15-release-builds-design.md); [releasing.md](../releasing.md) |
| 2026-12-16 | The tool was renamed to IsolateScope. | Commit `e1056e4` |
| 2026-12-17 | The one-time notarization workflow was removed after Apple accepted 0.1.0. Manual release builds may use an Intel runner when Apple silicon runners are full. | Commits `1504981`, `c65405f`; [releasing.md](../releasing.md) |
| 2026-12-18 | Android device monitoring, CSV export and Logcat over USB or Wi-Fi added. No root, app change or VM service needed; Logcat capture stops at an estimated 128 MiB per session. | Commit `3c37e2a`; README |
| 2026-12-18 | The app, CLI and desktop packages were renamed to TraceFlare. On first launch it copies settings from an earlier installation. | Commit `ec94805`; README "Install" |
| 2026-12-22 | Network's list floor is 640 px: below a 1128 px window the request details open over the list, and at or above it the table scrolls sideways to reach the columns that do not fit. Performance keeps 672 px, the sum of its columns (first recorded as 541, a wrong measurement), and Logs 472 px. | Issue 1 comment (user decision on A1); [requirements.md](../work/1-details-panel/requirements.md) |
| 2026-12-22 | The shell's page area never grows past the window (`min_w_0`). Network, Logs and Performance show their details through one shared split: the pane keeps the width the user set (a fixed resizable panel, clamped to 280 to 640 at the end of each drag in this repo, gpui-kit unchanged), and the layout is chosen at render time from the window width minus the measured body inset. | [specs.md](../work/1-details-panel/specs.md) §2 to §4 (design, not yet implemented) |
| 2026-12-22 | The Network and Logs details scroll as one area: one scrolling `div` per pane, with body, message and stack lines drawn by a windowed custom element (`Lines`) and a pinned section heading chosen in the same prepaint. No section scrolls on its own. GPUI `list`, `uniform_list` and `v_virtual_list` were rejected for this. Memory and Performance are unchanged. | [specs.md](../work/7-details-scroll/specs.md) §1 to §3 (design, not yet implemented) |
