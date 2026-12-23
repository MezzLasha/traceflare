# Details panel: plan

Stage 3 of issue 1. It turns [specs.md](specs.md) into three tasks that meet [requirements.md](requirements.md) (R1 to R14).
Paths are under `crates/traceflare_app/src/` unless they say otherwise. Each task has its own issue, attached to issue 1
as a sub-issue, with the full brief.

## Tasks

| Id | What it does | Files | Depends on | Size | Covers | Check |
| --- | --- | --- | --- | --- | --- | --- |
| T1 ([#3](https://github.com/MezzLasha/traceflare/issues/3)) | `.min_w_0()` on `page-area`, so no page grows past the window and the Network table scrolls sideways. Measures the Memory tabs with heap data at 960 before and after. | `shell/mod.rs`, `tools/network/view.rs`, `tools/network/table.rs` (test ids on the Waterfall header and cells) | none | medium | C1, R2 (page width), R14; spec §2, §6 | Tests `page_area_never_grows_past_the_window`, `memory_details_stay_on_screen_at_the_minimum_window`, `the_table_scrolls_sideways_to_the_waterfall_column`. Commands below. |
| T2 ([#4](https://github.com/MezzLasha/traceflare/issues/4)) | New shared `DetailsSplit`: layout chosen at render time from the window width and the measured inset; the pane over the list when list and pane do not fit; the three `with_details` deleted; Close returns focus to the list. Divider behaviour unchanged. | `traceflare_ui/src/tokens.rs`, `tools/details_split.rs` (new), `tools/mod.rs`, `tools/network/{details,view}.rs`, `tools/logs/{details,view}.rs`, `tools/performance/{details,view,frames_table}.rs`, `test_support.rs` (`bounds_of`) | T1 | large | R1, R2 (overlay), R5, R6, R7 (layout, selection, open state, scroll), R8, R9, R10, R11, R12, R13; spec §1, §3, §5, §7 | Tests listed below. Commands below. |
| T3 ([#5](https://github.com/MezzLasha/traceflare/issues/5)) | Divider limits inside `DetailsSplit`: list floor, pane maximum from the body, `.fixed()` pane, clamp at drag end. | `tools/details_split.rs`, `test_support.rs` (`drag_divider`) | T2 | small | C2, C3, R2 (after drags), R3, R4, R7 (remembered width), R13; spec §4, §7 | Tests listed below. Commands below. |

Why three and not fewer: T1 is a complete, separately visible fix (every overflow with no pane open, and R14). T3's clamp
is the riskiest logic in the change (it works around a gpui-base defect) and reviews best on its own, on top of a
working split. Merging T2 and T3 would give one large pull request that mixes layout choice and drag maths.

Why not more: `DetailsSplit` has no caller until a tool uses it, and clippy runs with `-D warnings`, so the module, the
tokens it reads and all three tool migrations land together in T2. `test_support` is `#[cfg(test)]` (`lib.rs:18-19`),
so each new helper lands with its first caller (`bounds_of` in T2, `drag_divider` in T3).

## Waves

| Wave | Tasks | Why this order |
| --- | --- | --- |
| 1 | T1 | Without it the body is wider than the window, so an overlay that covers the body would itself be cut off. |
| 2 | T2 | Needs the page area that never grows. Edits `network/view.rs`, which T1 also edits. |
| 3 | T3 | Edits `details_split.rs` and `test_support.rs`, both of which T2 creates or edits. |

Each wave has one task, so no two tasks in a wave share a file. The work is one contained change along one chain, and
parallel waves would need tasks that edit the same files.

State of the branch after each wave, all compiling and free of warnings:

- After T1: no page overflows. Network at 960 with the pane open shows list 472 and pane 280 (requirements C1
  intervention). The divider still has C2 and C3.
- After T2: R1 and R6 to R12 hold. The list has no floor during a drag yet, and the stored width can still inflate.
  Nothing goes off screen, because the page area never grows. This is no worse than after T1.
- After T3: R1 to R14 hold.

## Checks per task

Every task runs, before it opens its pull request:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
git diff --name-only origin/master...HEAD | grep -xE 'Cargo\.(toml|lock)|README\.md|docs/features\.md'
git diff origin/master...HEAD -- crates | grep -nE '^\+.*(\bR[0-9]{1,2}\b|docs/(kb|work)|requirements\.md|specs\.md|plan\.md)'
```

The last two commands must print nothing. They keep the change out of the files upstream PR #9 touches, and keep the
code free of references to these documents and to requirement ids.

### T1

- `shell/mod.rs` `page_area_never_grows_past_the_window`: at 960 x 600 and 1280 x 800, Timeline, Performance with no
  frame selected, Memory, Network with no pane, Logs and Settings: `tool-page-<slug>` is `viewport - SIDEBAR_WIDTH`
  wide and its right edge is at or left of the viewport.
- `shell/mod.rs` `memory_details_stay_on_screen_at_the_minimum_window`: the **Memory width measurement** the spec left to
  the plan. Heap data from `test_support::heap_record`, window 960 x 600, the Classes, Leaks and Snapshot tabs each
  with a selection so that `class-details`, `leaks-details` and `heap-details` show. Asserts each pane's right edge is
  at or left of the viewport. Run once with `.min_w_0()` removed and once with it, with `--nocapture`, and put both
  sets of numbers (pane right edge minus viewport width) in the PR body. If the run with the fix still overflows,
  stop and report: the Memory pane is out of scope and needs a decision.
- `network/view.rs` `the_table_scrolls_sideways_to_the_waterfall_column`: at 960 x 600 with no pane and 1280 x 800
  with the pane open, the sideways scroll maximum is above 0; a sideways wheel past the end stops at the maximum; the
  Waterfall header and a row's Waterfall cell have the same left edge and both lie inside `net-list`.

```
cargo test -p traceflare_app --locked page_area_never_grows_past_the_window
cargo test -p traceflare_app --locked memory_details_stay_on_screen
cargo test -p traceflare_app --locked the_table_scrolls_sideways
```

### T2

In `tools/details_split.rs` `mod tests`, each over the three tools from one table of (open steps, pane id, overlay id,
Close id, list focus handle), plus the pinning assertions in `tokens.rs`:

- `layout_switches_where_the_list_floor_and_the_narrowest_pane_fit` (unit, R1): `layout_for` at floor + `DETAILS_MIN`
  minus 1, exact and plus 1 for each floor token; window switch widths 1128, 1160 and 960.
- `each_tool_switches_layout_at_its_window_width` (R1): Network 1127 and 1128, Performance 1159 and 1160, Logs 960.
  1280 x 800 is side by side in all three.
- `the_overlay_covers_the_body_and_stays_on_screen` (R2, R6): Network 960 and 1127, Performance 960 and 1159; overlay
  bounds equal `<tool>-body` bounds; pane and Close right edges at or left of the viewport.
- `crossing_the_switch_width_changes_only_the_layout` (R7): selection, `details_open()`, pane id and list scroll offset
  unchanged across a resize both ways.
- `crossing_the_switch_width_settles_in_one_frame` (spec §3): render one frame after the resize, read bounds, render
  again; nothing changes.
- `crossing_the_switch_width_rebuilds_no_chrome` (spec §7): the `perf.rs` counters `TitleBar`, `Sidebar` and the tool's
  toolbar do not rise.
- `close_returns_focus_to_the_list` (R8, R11): the **Close focus check** the spec left to the plan. Close at 960
  (overlay) and 1280 (side by side) in all three tools; afterwards the list's focus handle is focused, the overlay is
  gone and the list fills the body.
- `escape_in_the_overlay_keeps_the_dismissal_order` (R8): Network and Logs close the pane, then clear the selection.
  Performance's first Esc clears the frame and keeps the range. The existing
  `escape_closes_details_then_clears_selection_then_range` and `escape_closes_details_first` keep passing.
- `keys_in_the_overlay_move_the_selection_and_the_pane_follows` (R11): Down and j in Network and Logs at 960.
- `a_single_click_does_not_open_the_overlay` (R9) and `the_overlay_shows_nothing_without_a_selection` (R10): Network
  and Logs at 960.
- Loop 1 flags, in `tools/details_split.rs` and driven by real input: `tab_from_the_list_reaches_the_pane_controls`,
  `enter_and_space_activate_the_pane_controls`, `tab_never_lands_on_what_the_overlay_covers` and
  `escape_with_the_focus_in_the_pane_returns_it_to_the_list` (R11, R8); `the_chart_tooltip_does_not_show_over_the_overlay`
  (hover and click a bar, R6); `closing_while_no_frame_matches_the_filter_keeps_a_working_focus` and
  `escape_while_no_frame_matches_the_filter_keeps_a_working_focus` (a typed filter, R8). In
  `crossing_the_switch_width_changes_only_the_layout` Performance's scroll is the table's real first row, and the Esc
  tests assert where the focus is afterwards.
- Loop 2 flags (R11): press Tab and Shift+Tab from every covered stop in each tool. Focus Close and resize in
  each direction, then press Esc immediately. After an overlay becomes a side-by-side pane, verify that Tab can leave it.
  Resize with the palette open and verify that dismissing it returns focus to the same pane button.
- `the_overlay_fades_in_unless_motion_is_reduced` (R12): the **reduced-motion check** the spec left to the plan. The
  gpui-kit test module does not inspect pixels, so a test-only thread-local records the animator's last progress value
  (precedent: `CELLS` in `network/table.rs`). With `cx.set_reduce_motion(true)` the first frame records 1.0. Without
  it, the first frame records less than 1.0, which shows the test can fail.

```
cargo test -p traceflare_ui --locked tokens
cargo test -p traceflare_app --locked details_split
cargo test -p traceflare_app --locked escape_closes_details
```

By hand on macOS: with System Settings > Accessibility > Display > Reduce motion on, the overlay appears with no fade.

### T3

In `tools/details_split.rs` `mod tests`, each over the three tools:

- `the_divider_stops_at_its_limits` (R3): drag far left, far right, far left again in windows 960, 1100, 1280, 1600 and
  1800 wherever the tool is side by side (Network from 1280, Performance from 1100, Logs at all five). Pane 280 to 640,
  list at or above its floor token, the pane's left edge where the drag stopped.
- `the_remembered_width_is_never_inflated` (R4): far-left drag at 1400 (Network and Performance also at 1800), resize
  to Logs 960, Network 1128, Performance 1160, resize back. The pane returns to the width at the end of the drag.
- `the_pane_keeps_its_width_across_the_switch` (R7): set a width, resize into the overlay and back, same width.
- `nothing_is_off_screen_after_drags_and_resizes` (R2): after the sequences above, pane, list and Close right edges at
  or left of the viewport.
- `the_frames_table_shows_every_column_at_its_floor` (spec §7): Performance at window 1160, list at
  `FRAMES_LIST_MIN`, sideways scroll maximum 0.

```
cargo test -p traceflare_app --locked details_split
cargo test --workspace --release --locked -- budget --nocapture
```

## How it ships

- `issue-1-details-panel` in the fork is the integration branch. Each task branches from it and opens a pull request
  into it in the fork, referring to its sub-issue. CI runs on pull requests and must pass on macOS, Windows and Linux.
  A task merges only after its wave's predecessor has merged, and it rebases on the integration branch first.
- The final upstream pull request needs the user's go. It is one clean branch from `origin/master` that holds only
  the code and tests: no `docs/kb` and no `docs/work`. Code comments must not refer to those files or to requirement ids
  such as R4; the grep in "Checks per task" enforces that for each task, and it runs once more on the upstream branch.
  Build it with `git checkout -b <name> origin/master` and
  `git checkout fork/issue-1-details-panel -- crates`, then check `git diff --stat origin/master` lists only files
  under `crates/`.
- Upstream PR #9 (0.2.0 docs) touches `Cargo.lock`, `Cargo.toml`, `README.md` and `docs/features.md`. No task edits
  them. If #9 merges first, the upstream branch is rebuilt from the new `origin/master`, and the three checks run again.
- Screenshots and recordings (CONTRIBUTING.md asks for them on UI changes). Each task makes its own, in the real app
  on macOS connected to `fixtures/jank_lab`, and attaches them to its fork pull request. The upstream pull request
  reuses them.

| Shot | Task |
| --- | --- |
| Network at 960 x 600, no pane: before (Size and Waterfall cut off) and after (scrolled to Waterfall) | T1 |
| Network overlay at 960 x 600, dark and light theme | T2 |
| Performance overlay at 960 x 600 | T2 |
| Logs side by side at 960 x 600 | T2 |
| Recording: a Network request open while the window is resized across 1128 | T2 |
| Recording: Network at 1400, divider dragged far left, far right and left again, then the window resized to 1128 and back | T3 |

## Flags

Checked against the code while planning. None blocks the spec. Each is a detail the implementing task must handle, and
each is already in that task's issue.

1. **Performance has no `window` where the split is built.** The spec (§1) says the `with_details` callers are in
   `render`. Performance calls it from `render_frames(&mut self, cx)` (`tools/performance/view.rs:520` and `:631`),
   which `render` calls at `:666` without `window`. T2 passes `window` through. Network (`network/view.rs:777`) and
   Logs (`logs/view.rs:1478`) are inside `render`.
2. **Performance's wrapper exists only while the pane is open.** `with_details` returns `main` as is when closed and
   wraps the split in `div().flex_1().min_h_0().w_full()` when open (`performance/details.rs:536-562`). The spec keeps
   "its outer wrapper around the result". T2 applies the wrapper in both states, since `<body>` is now always there.
3. **Close cannot reach the list's focus from where it lives.** Network's `focus_table` is private to `view.rs`
   (`network/view.rs:223`), and the Close button is in `details.rs` (`:759`); the public `focus_handle(cx)` (`:219`)
   works. Performance's `list` field is private (`performance/view.rs:78`) and its accessor is test-only (`:170-173`);
   T2 makes the field `pub(super)`. The Performance Close listener runs on `PerformanceView` through the pane's
   `Facet` (`facet.rs:64`), so the view is reachable. Logs has a public `focus_handle()` (`logs/view.rs:302`).
4. **`cubic_bezier` is in gpui-base, not gpui-pre.** gpui-pre 0.3.12 has only `linear`, `quadratic`, `ease_in_out`,
   `ease_out_quint`, `bounce` and `pulsating_between` (`elements/animation.rs`). The spec's `cubic_bezier(EASE_OUT)` is
   `gpui_kit::base::animation::cubic_bezier(x1, y1, x2, y2)` (gpui-base 0.10.0 `src/animation.rs:14`). It takes four
   floats, not the token array, so T2 destructures `motion::EASE_OUT` as `traceflare_ui/src/theme.rs:206` does.
5. **R14's header check has nothing to find.** No Network header or cell carries an id (`tools/network/table.rs` has no
   `.id(` or `.test_support()`). T1 adds test ids to the Waterfall cell in `render_td` and overrides `render_th` for
   that column; the delegate default is `div().w_full().child(name)` (gpui-component 0.10.0 `table/delegate.rs:102`),
   so the override changes nothing visible.
6. **R12's opacity is not observable in tests.** The spec's risk note proposes a test that "the overlay appears at full
   opacity in one frame". The gpui-kit test module does not inspect pixels, so T2 records the animator's progress in a
   test-only thread-local (see T2's checks).
7. **R7's "remembered width unchanged" needs T3.** Without `.fixed()`, the state rescales proportionally when the split
   comes back after an overlay (spec §4). T2 covers R7's layout, selection, open state and scroll. T3 covers the width.
