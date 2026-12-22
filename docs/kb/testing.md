# Testing

Add tests with every change ([CONTRIBUTING.md](../../CONTRIBUTING.md)). "Unknown" means the repo gives
no answer.

## CI check commands (exact)

A pull request must pass all of these ([`ci.yml`](../../.github/workflows/ci.yml), CONTRIBUTING.md
"Checks", [PR template](../../.github/pull_request_template.md)). Run them locally before pushing.

```
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

- `cargo fmt` runs only on the Linux runner; clippy and tests run on macOS, Windows and Linux.
- Licence check (job `licenses`): `cargo-deny-action` with `check licenses`. Locally: `cargo deny check licenses`.
- Release-mode budget tests (report only on CI):
  `cargo test --workspace --release --locked -- budget --nocapture`. Enforce them on a reference machine
  with `TRACEFLARE_BUDGETS=strict cargo test --workspace --release -- budget`
  ([README](../../README.md) "Release budgets").
- Fixture app (`jank_lab` job, Flutter 3.41.9 and 3.50.0), in `fixtures/jank_lab`: `flutter pub get`,
  `flutter analyze`, `flutter test`.
- Live capture test (`jank_lab_live` job, debug and profile): `xvfb-run -a scripts/jank-lab-it.sh <mode>`.
  It is ignored unless `TRACEFLARE_JANK_LAB=1`; the script sets that up (README "Live integration test").
- The shell tests under [`scripts/tests/`](../../scripts/tests) are not run by `ci.yml`; run them by hand
  after changing the script they cover (each file says how).

## Where tests live and how they are structured

- Core crates test logic without a window (CONTRIBUTING.md; design §11). `traceflare_capture` replays
  recorded VM service traffic in `crates/traceflare_capture/tests/`.
- `traceflare_app` tests the UI in `#[cfg(test)] mod tests` inside each view file, using the helpers in
  [`crates/traceflare_app/src/test_support.rs`](../../crates/traceflare_app/src/test_support.rs).
- Assert what a user can observe: elements present, labels, selection, counts, bounds. Do not assert
  internals that a refactor could change.

## Window and layout tests (GPUI test context)

The pattern, from `tools/network/view.rs`, `tools/logs/view.rs`, `shell/mod.rs` and
`tools/performance/cpu_tab.rs`:

1. Declare `#[gpui_kit::test] fn name(cx: &mut TestAppContext)`.
2. Build data: `snapshot(|w, run| ...)` from `test_support`, usually with the synthetic generators in
   `traceflare_store::synth` (`logs`, `requests`, `perf`); or `writer()` plus `w.publish()` when the test
   publishes several snapshots.
3. Open the shell: `open_shell_snapshot(cx, snap)` (fixed session), `open_shell(cx)` (empty), or
   `open_shell_fake(cx)` when the test must change connection state through the returned `FakeHandle`.
   They never install a real capture host, so no test touches the real DTD registry.
4. **Set the window size.** `cx.simulate_resize(traceflare_ui::tokens::layout::WINDOW_MIN)` (960x600) is
   the standard small size; `shell/mod.rs` also resizes to a larger one with
   `gpui_kit::size(gpui_kit::px(1400.), gpui_kit::px(700.))`. Resize before opening the tool, as the
   existing tests do. The default size of a test window: unknown.
5. Open a tool: `press(cx, "cmd-4", "ctrl-4")` (mac key, other key). Digits follow `Tool::ALL`:
   1 Timeline, 2 Performance, 3 Memory, 4 Network, 5 Logs. Or dispatch an action such as
   `cx.dispatch_action(ShowPerformance)`. Then `cx.run_until_parked()`.
6. **Render before you read.** State changes show up only after a frame. Each view test defines a small
   `frame(cx)` that calls `window.render_frame(cx)` twice. To mimic the platform without forcing a
   refresh, use `window.draw(cx).clear(cx)` (the `draw_frame` helper in `shell/mod.rs`).
7. Find elements. An element is findable only if it has an id and `.test_support()`. Then use
   `window.try_find(id)`, `window.find(id)` (an element snapshot with `.bounds()` and `.label()`), the
   `exists(cx, id)` helper, and scoped lookups such as `window.within("net-tabs")`.
8. Interact: `window.click(id, cx)`, `cx.simulate_keystrokes("enter")`, `press`, and for coordinates
   `cx.simulate_mouse_move(at, None, Modifiers::none())` and `cx.simulate_click(at, ...)` (see
   `the_flame_chart_selects_zooms_and_fits`). The pinned `gpui-kit` test module also offers
   `drag(from, to, cx)` and `drag_to(from_id, to_id, cx)`; nothing in the repo uses them yet.
9. For layout, read element `bounds()` and compare with tokens (`layout::DETAILS_MIN`, `DETAILS_MAX`,
   `DETAILS_WIDTH`, `SIDEBAR_WIDTH`), never with copied numbers. Existing layout-style tests:
   `renders_only_visible_rows_at_one_million` (rows built stay below a bound at any size),
   `resizing_the_window_rebuilds_the_strip_for_the_new_width` and `settings_page_scrolls_in_a_short_window`
   (`shell/mod.rs`).
10. To prove that something was not rebuilt, compare the render counters in
    [`perf.rs`](../../crates/traceflare_app/src/perf.rs) before and after (see
    `scrolling_the_table_rebuilds_neither_the_toolbar_nor_the_chrome`).

Gaps to know about: no existing test measures or drags the details split (`net-split`, `logs-split`,
`perf-split`), and no test refers to those ids. Whether the split elements can be found by `find` today:
unknown; a new split test may have to add `.test_support()`.
Verifying visuals beyond element bounds (pixels): unknown; the `gpui-kit` test module "does not inspect
rendered pixels" (its module doc), so UI pull requests also carry a screenshot or recording
(CONTRIBUTING.md).

## Performance budgets

Budget tests (name contains `budget`) always run and print what they measure; they fail the build only
with `TRACEFLARE_BUDGETS=strict`. Budgets come from [design §10.2](../design/2026-11-18-traceflare-design.md).
Hosted runners are slower than the reference machine, so CI reports only (`ci.yml` comment).
`traceflare bench-ui <scenario>` replays scripted UI interactions and prints frame times as JSON
(README "Command line").

## Known flakiness

The live `jank_lab` test and a few load-sensitive tests are recorded as flaky with the cause unknown
([m4-review.md](../milestones/m4-review.md), "Known flaky tests"). Do not retry blindly; read the record.
