# Details scrolling: plan

Stage 3 of issue 7 (upstream issue 11). It turns [specs.md](specs.md) into four tasks that meet
[requirements.md](requirements.md) (R1 to R27). Paths are under `crates/traceflare_app/src/` unless they say otherwise.
Each task has its own issue, attached to issue 7 as a sub-issue, with the full brief.

The design rests on spikes S1 and S2. Both passed on PR 8's head (`95ed8f0`), as did S3 to S6 (specs §9). No fallback
applies, and the design is unchanged except for focus (specs §6): heading focus handles come from `DetailsSplit`, Esc
needs no new code, and the pane's last tab stop is now its last heading. After stage 3 the user added R27 (a click in
the details keeps the list's focus); it is folded into T3 for Network and T4 for Logs. Issue 13 lands before T1 and
may remove `overlay_tab_bindings`; no task builds on them.

## The failing test

The bug reproduces on PR 8's head. One wheel step of -100 px over a 200-line response body moves the section heading
100 px and the body's lines 200 px, beside the list (window 1280 x 1000) and over it (960 x 1000). T1 adds this test to
`tools/network/view.rs` `mod tests` first and sees it fail with `left: 200px, right: 100px`:

```rust
/// One wheel step over a response body, with the window `width` wide.
fn wheel_over_a_body(cx: &mut TestAppContext, width: f32) {
    use crate::test_support::bounds_of;
    use gpui_kit::{Modifiers, ScrollDelta, ScrollEvent, point, px, size};
    let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let snap = snapshot(|w, run| {
        let id = put(w, run, 0, |u| u.error = None);
        w.set_body_state(id, BodyKind::Response, body(text.as_bytes(), text.len() as u64));
    });
    let (_shell, _view, cx) = open_details_over(cx, snap, 0);
    cx.simulate_resize(size(px(width), px(1000.)));
    cx.run_until_parked();
    frame(cx);
    let top = |cx: &mut VisualTestContext, id: &'static str| bounds_of(cx, id).top();
    let heading = top(cx, "net-sec-response-body");
    let line = top(cx, "net-body-line-10");
    let over = bounds_of(cx, "net-body-line-2").center();
    cx.simulate_event(ScrollEvent {
        position: over,
        delta: ScrollDelta::Pixels(point(px(0.), px(-100.))),
        modifiers: Modifiers::none(),
        ..Default::default()
    });
    frame(cx);
    let heading_moved = heading - top(cx, "net-sec-response-body");
    let line_moved = line - top(cx, "net-body-line-10");
    assert_eq!(heading_moved, px(100.), "the details scroll by the wheel's distance");
    assert_eq!(line_moved, heading_moved, "the body's lines move with their heading");
}

#[gpui_kit::test]
fn a_wheel_over_a_body_moves_it_with_its_heading_beside_the_list(cx: &mut TestAppContext) {
    wheel_over_a_body(cx, 1280.);
}

#[gpui_kit::test]
fn a_wheel_over_a_body_moves_it_with_its_heading_over_the_list(cx: &mut TestAppContext) {
    wheel_over_a_body(cx, 960.);
}
```

Measured on the base: both tests fail on the second assertion, `left: 200px, right: 100px`. T1 may replace
`bounds_of(.., "net-body-line-2")` with the `test_support::wheel` helper it adds; the two assertions stay.

## Tasks

| Id | What it does | Files | Depends on | Size | Covers | Check |
| --- | --- | --- | --- | --- | --- | --- |
| T1 ([#9](https://github.com/MezzLasha/traceflare/issues/9)) | One scroll area in Network. New `tools/details_scroll.rs` with `ScrollState` (handle and collapsed set), `Lines` (windowed fixed-height rows), `Section`, `HeadingAction` and `details_scroll()`, which puts every section in one scrolling `div`. Network's bodies use `Lines`; `BODY_ROWS`, the two `UniformListScrollHandle`s and `DetailsState::collapsed` go. A new selection or session resets the offset. Section spacing as specs §2. | `tools/details_scroll.rs` (new), `tools/mod.rs`, `tools/network/details.rs`, `tools/network/view.rs` (tests), `test_support.rs` (`wheel`) | issues 4 and 5 merged into the integration branch | large | R1, R2, R3, R4, R6, R14, R17, R18, R23, R24 (wheel and toggle frames), R26, all in Network; specs §1, §2 | Tests in "T1" below. Commands below. |
| T2 ([#10](https://github.com/MezzLasha/traceflare/issues/10)) | The pinned heading and scroll anchoring in Network. `DetailsScroll` and `Probe` elements, `Frame`, `Anchor` and `Target`; the pinned copy with its toggle and Copy body action, pushed by the next heading, under `block_mouse_except_scroll`; `reveal()`; `last_shown` keeps the previous preview while "Load full body" renders. Adds the R25 budget test. | `tools/details_scroll.rs`, `tools/network/details.rs`, `tools/network/view.rs` (tests) | T1 | large | R7, R8, R9, R10, R11, R12, R13, R15, R16, R24 (handover frame), R25, in Network; specs §3, §4 | Tests in "T2" below. Commands below. |
| T3 ([#11](https://github.com/MezzLasha/traceflare/issues/11)) | Keyboard headings, and clicks that keep the list's focus. `DetailsSplit::pane_focus` (the header button map becomes `pane_handles`); headings are tab stops with the 2 px ring and `aria_expanded`; the pinned copy draws the ring of its focused section; a focused heading below or under the view is revealed. A mouse-down listener that calls `prevent_default` on `net-details` and on each heading row, so a click there takes no focus. Updates the `details_split.rs` tests that name Close as the pane's last stop. | `tools/details_scroll.rs`, `tools/details_split.rs`, `tools/network/details.rs`, `tools/network/view.rs` (tests) | T2 | medium | R19, R20, R21, R22, R27, in Network, both layouts; specs §6 | Tests in "T3" below. Commands below. |
| T4 ([#12](https://github.com/MezzLasha/traceflare/issues/12)) | Logs on the shared scroll area. The "Details" row stays fixed; Overview, Related, Summary, Caused by widget, Stack trace and Message become sections; the stack and message use `Lines`; `message_scroll` and `stack_scroll` go; Logs keeps its own collapsed set. The same mouse-down listener on `logs-details` (R27). `details_scroll` gets the pane's `DetailsSplit` and makes the headings' focus handles; `DetailsSplit` already takes the focus off what a pane stops drawing (specs §6). | `tools/logs/details.rs`, `tools/logs/view.rs` (tests), `tools/details_split.rs` (test data only: `Case::last_stop` for Logs) | T3 | large | R1, R2, R3, R5, R6, R7 to R24, R26, R27, in Logs; specs §5 | Tests in "T4" below. Commands below. |

Why four. T1 alone fixes the reported bug (no nested scrolling) and is a complete, visible change. T2 adds the two
custom elements whose correctness rests on S1, and it reviews best on top of a working single scroll area; its budget
test belongs with the per-frame work it measures. T3 is a separate concern, keyboard focus, and the only task that
touches `DetailsSplit`. R27 goes into T3 because its heading half needs the focusable headings T3 adds, and its pane
half is two lines in a file T3 already edits; a task of its own would edit the same files in the same wave. T4 repeats T1 to T3 for a pane with different content, after the shared code has settled in
Network.

Why not fewer. T1 and T2 together are about two custom elements, the anchor logic and twenty-odd tests in one pull
request. T3 folded into T2 would mix PR 8's focus code into a review about layout and scrolling.

Why not more. `details_scroll.rs` has no caller until a pane uses it, and clippy runs with `-D warnings`, so each piece of
it lands with Network's use of it. `test_support` is `#[cfg(test)]`, so `wheel` lands with its first caller in T1.

## Waves

| Wave | Tasks | Why this order |
| --- | --- | --- |
| 0 | merge issues 4, 5 and 13 | Every task edits files that PR 8, issue 5 and issue 13 change (`details_split.rs`, both `details.rs`, `test_support.rs`). |
| 1 | T1 | Creates `details_scroll.rs`. |
| 2 | T2 | Edits `details_scroll.rs` and `network/details.rs`, which T1 creates or edits. |
| 3 | T3 | Edits the same files as T2, and `details_split.rs`. |
| 4 | T4 | Uses all of `details_scroll.rs`, and edits the `details_split.rs` test data that T3 adds. |

Each wave has one task, so no two tasks in a wave share a file. The work is one chain through `details_scroll.rs`; any
parallel task would edit it too.

State of the branch after each wave, all compiling with no warnings:

- After T1: Network has one scroll area and the bug is fixed. No pinned heading; toggling a section deep in a body
  keeps the offset, so content may jump (R12 not yet met). Logs is unchanged. No worse than the base anywhere.
- After T2: Network meets R1 to R18 and R23 to R26. Headings take clicks only, as on the base.
- After T3: Network meets every requirement in both layouts. A click in the Logs details still takes focus, as today.
- After T4: Logs meets every requirement too. R1 to R27 hold.

## Checks per task

Every task runs, before it opens its pull request, with the build variables the factory uses:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
git diff origin/master...HEAD -- crates | grep -nE '^\+.*(\bR[0-9]{1,2}\b|docs/(kb|work)|requirements\.md|specs\.md|plan\.md)'
```

The last command must print nothing: code and comments carry no requirement ids and no references to these documents.
T2 also runs `cargo test -p traceflare_app --release --locked -- budget --nocapture` and pastes the printed numbers
into its pull request.

Each test below names what it asserts. "Both layouts" means at 1280 (beside the list) and 960 (over it) for Network,
and at 1280 and `Case::Logs.narrow()` for Logs. Every test uses element bounds, labels, `focused()`, `expanded()` and
counters, never `ScrollState` internals.

### T1

New, in `tools/network/view.rs` `mod tests`:

- `a_wheel_over_a_body_moves_it_with_its_heading_beside_the_list` and `..._over_the_list` (R1): the failing test above.
  Written first; fails on the base.
- `body_lines_stay_one_row_apart_at_every_offset` (R2): a 10,000-line body; after each of five wheel steps, lines `i`
  and `i + 1` are `row::LOG` apart and the heading-to-line distance equals the first one measured.
- `collapsing_a_body_changes_the_height_by_its_content_only` (R3): `net-details-scroll`'s scroll range before and after
  collapsing Response body differs by that section's content height, read from bounds.
- `selecting_another_request_scrolls_the_details_to_the_top` (R14) and `a_new_session_scrolls_the_details_to_the_top`
  (R17): wheel down, select row 1 (or publish a new session); `net-sec-overview`'s top equals `net-details-scroll`'s top.
  A collapsed section stays collapsed (R6).
- `long_body_lines_are_cut_with_an_ellipsis` (R18): a 3,000-character line shows as one `row::LOG` row; Copy body
  copies the whole text.
- `a_one_mebibyte_body_builds_only_visible_lines` (R23): a body of 1,048,575 one-byte lines; at `WINDOW_MIN` and
  1800 x 1000, at the top, the middle and the end (reached with `test_support::wheel` steps, or by wheeling with a
  large delta), `0 < LINES <= 2 * ceil(viewport / row::LOG)` for one `render_frame`, and a `try_find` over the first
  400 line ids agrees with what is on screen.
- `toggling_and_wheeling_a_huge_body_build_only_visible_lines` (R24): the same body; on the frame after a wheel step and
  after each toggle, the counter is within R23's bound.
- `scrolling_the_details_rebuilds_no_chrome` (R26): six wheels over the pane; `TitleBar`, `Sidebar`, `Strip` and
  `NetworkToolbar` deltas are 0 (the pattern of `scrolling_the_table_rebuilds_neither_the_toolbar_nor_the_chrome`).

Existing tests that change:

- `details_open_on_selection_with_sections` (`network/view.rs:1489`), `a_truncated_json_body_is_text_without_the_invalid_note`
  (`1620`), `invalid_json_and_binary_bodies_show_notes` (`1639`) and the image fallback test (`1885-1900`) read
  `net-body-line-*`. Rows are now built only on screen. Each keeps its assertions; where its body is below the fold
  at the test's window size, it first scrolls with `test_support::wheel` over `net-details-scroll`. Why: the old inner
  list built its first rows even when the body was off screen.
- `rendered_lines_are_cached_per_body` (`1596`): unchanged; `RENDER_JOBS` and the cache do not change.

### T2

New, in `tools/network/view.rs` `mod tests`:

- `exactly_one_heading_is_at_the_top_edge` (R7, R8, both layouts): at offsets 0, 1, mid-section, at each section's top,
  and the end, exactly one of `net-pinned` and the in-view section's `net-sec-*` has its top at `net-details-scroll`'s
  top, and its label is that section's title. At offset 0 and with everything fitting, `net-pinned` is absent.
- `the_next_heading_pushes_the_pinned_one_up` (R9): stepping 1 px at a time across a handover, `net-pinned`'s bottom is
  never below the next heading's top.
- `the_pinned_heading_toggles_and_copies_its_section` (R10, R11, R21 labels): click `net-pinned-toggle` and
  `net-pinned-action`; the section collapses and the clipboard holds the body; `net-pinned`'s top is never above
  `net-details-scroll`'s top; its label matches the section's.
- `collapsing_from_the_pinned_heading_keeps_it_at_the_top` (R12): deep in a 2,000-line body, collapse from the pinned
  heading; the section's own heading is at the top edge with Timing right under it; expand again; line 0 is right under
  the heading. Also in the flow: a heading toggled mid-screen keeps its screen position.
- `content_above_a_toggled_heading_does_not_move` (R13).
- `content_arriving_above_the_view_keeps_it_still` (R15): publish a snapshot that adds headers and timing above the
  view; the in-view title and the first visible line's top are unchanged. At offset 0 the view stays at 0.
- `loading_the_full_body_keeps_the_line_at_the_top` (R16): with the top edge inside the body, load the full body; on
  every frame until the new preview lands, the in-view section is still Response body; afterwards the same line index is
  at the top edge.
- `a_handover_frame_builds_only_visible_lines` (R24): the R23 body; the counter on the handover frames stays within the
  bound.
- `details_scroll_budget` (R25, `#[cfg(not(debug_assertions))]` or run only in release): wheels through the R23 body at
  1800 x 1000 in steps of -120 px; times each `window.draw`; reports p99 and max frame time and checks them with
  `traceflare_store::budget::check` against 8.3 ms and 16.7 ms, and p99 UI-thread time against 4 ms. If it misses, the
  list refactor in specs §10 comes back as a task.

Existing tests that change: none.

### T3

New, in `tools/network/view.rs` `mod tests` (both layouts in each):

- `tab_from_the_list_reaches_every_heading_in_order` (R19): Tab from the list visits the three header buttons, then the
  seven or eight headings top to bottom (Error only with an error).
- `enter_and_space_toggle_a_focused_heading` (R19): Enter collapses, Space expands; `expanded()` follows.
- `a_heading_shows_the_focus_ring_only_from_the_keyboard` (R19): bounds do not change between unfocused, clicked and
  Tab-focused (the border is always there). The ring colour is checked in the screenshot.
- `tab_to_a_heading_below_the_view_scrolls_it_into_view` (R20): in a short window, Tab to Timing; its bounds lie inside
  `net-details-scroll` and below `net-pinned` (or `net-pinned` is absent).
- `headings_carry_their_title_and_state` (R21): `label()` and `expanded()` of every `net-sec-*` and of `net-pinned-toggle`.
- `escape_on_a_heading_closes_the_details_and_focuses_the_list` (R22).
- `a_focused_heading_keeps_focus_across_the_layout_switch`: focus Request headers, resize 1280 to 960 and back; still
  focused.
- `a_click_in_the_details_keeps_the_list_focused` (R27, both layouts): focus the list; click `net-details-url`, then
  `net-sec-overview`, then a body line; after each, Down and then j move the selection by one and the details show the
  new request; the Overview click still toggled its section. Written first; fails on the base at the first click.
- `tab_still_reaches_a_heading_after_a_click` (R27, R19): after the clicks above, Tab from the list reaches
  `net-sec-overview` and Enter toggles it.

Existing tests that change, in `tools/details_split.rs`. Issue 13 rewrites the overlay's Tab handling before T1, so
T3 updates the tests as issue 13 leaves them:

- Any test that expects Close as the pane's last tab stop (on PR 8, `covered_stops_enter_the_overlay_at_the_correct_end`
  with Shift+Tab) expects `case.last_stop()`, a new `Case` method: `net-sec-related` for Network, `logs-details-close`
  for Logs (until T4) and `details-close` for Performance. Why: the headings are tab stops after Close.
- `tab_leaves_the_side_by_side_pane_after_an_overlay`, if it still exists: tab to `case.last_stop()`, then assert that
  one more Tab leaves the pane's container. Why: after Close, Tab now lands on a heading, so the old "no header control
  is focused" check would pass without testing that focus leaves.
- Tests that tab to the header buttons, Enter and Space on them, Esc and resize: unchanged; the header buttons still come
  first. Nothing in T3 uses `overlay_tab_bindings`.

### T4

New, in `tools/logs/view.rs` `mod tests`, the Logs forms of the Network tests, ids `logs-details-scroll`,
`details-section-{key}`, `logs-pinned*`, `details-line-*` and `details-stack-*`:

- `a_wheel_over_the_stack_moves_it_with_its_heading` (R1): first written against the base, where a wheel over
  `logs-details-stack` moves the stack and not `details-section-message` (requirements, confirm-first item 2). Also
  the message lines (R2).
- `logs_sections_come_in_order_and_collapse` (R3, R5, R6): Overview, Related, Summary, Caused by widget, Stack trace,
  Message for a Flutter error; Overview, Related, Message otherwise; a collapsed section stays collapsed for the next
  record and is independent of Network's.
- `exactly_one_heading_is_at_the_top_edge`, `the_next_heading_pushes_the_pinned_one_up`,
  `collapsing_from_the_pinned_heading_keeps_it_at_the_top`, `selecting_another_line_scrolls_the_details_to_the_top`,
  `a_new_session_scrolls_the_details_to_the_top` (R7 to R14, R17), both layouts.
- `a_line_arriving_in_a_live_related_section_keeps_the_view_still` (R15).
- `tab_from_the_list_reaches_every_heading_in_order`, `enter_and_space_toggle_a_focused_heading`,
  `escape_on_a_heading_closes_the_details_and_focuses_the_list` (R19 to R22), both layouts.
- `a_one_mebibyte_message_builds_only_visible_lines` (R23, R24): 1 MiB of one-byte lines, the same bounds and frames as
  Network.
- `scrolling_the_details_rebuilds_no_chrome` (R26) with `LogsToolbar`.
- `a_click_in_the_details_keeps_the_list_focused` (R27, both layouts): click `details-time`, a heading and a message
  line; Down and j still move the selection each time; the heading still toggled.

Existing tests that change:

- `details_show_full_text_and_metadata` (`logs/view.rs:2290`) and the session tests reading `details-line-0` (`2598`,
  `2636`): the message is now after Overview and Related, so each scrolls to it with `wheel` first where the
  message is below the fold at its window size.
- `a_ten_thousand_line_record_stays_virtualised_in_details` (`2325`): its bound becomes R23's,
  `2 * ceil(viewport / row::LOG)`.
- `details_show_flutter_error_sections` (`2337`): unchanged; heading ids and labels are kept.
- `logs-related-heading` goes, since the Related section's heading replaces it; any test reading it reads
  `details-section-related` instead.
- `tools/details_split.rs` `Case::last_stop()` for Logs becomes `details-section-message`.

## R27: a click in the details keeps the list's focus

Folded into T3 (Network) and T4 (Logs); design in specs §6, "Clicks keep the list's focus". Today a mouse down anywhere
in the pane focuses the pane's container, so the list loses focus and the arrow keys, j and k stop moving the selection
(measured at stage 3 in Network and Logs, both layouts). The fix is a `prevent_default` mouse-down listener on the pane
root and on each heading row; neither is in `DetailsSplit`, so Performance takes clicks as before. A stage 3 spike in Network with
focusable headings confirmed it: after a click on `net-details-url` or a heading the list kept focus and Down moved the
selection, the heading click still toggled its section, and Tab and Enter still reached and toggled the heading.

## How it ships

- **Integration branch.** `issue-7-details-scroll` in the fork holds these documents. Before T1 it takes in the
  finished code of issue 4 (PR 8, `issue-4-details-overlay`) and issue 5, by merging them once each is final.
- **One PR per task.** Each task branches from the integration branch (`issue-7-t1-one-scroll-area`,
  `issue-7-t2-pinned-heading`, `issue-7-t3-keyboard-headings`, `issue-7-t4-logs-sections`) and opens a PR into
  `issue-7-details-scroll` in the fork. The next task starts after the previous one merges.
- **Upstream.** Only with the user's go, and after the upstream PR for issue 1. One clean branch from `origin/master`
  with the code and tests of T1 to T4 only: no `docs/`, no fork history. Its description follows the repo's PR
  template. Nothing is pushed to or opened on `origin` before then.
- **Code comments** say what the code does and why, with no requirement ids and no paths under `docs/` (checked by the
  last command in "Checks per task").

Screenshots and recordings the PRs need (the GPUI test module does not inspect pixels, so UI PRs carry them):

1. T1: a recording of a trackpad scroll over a long response body, before (body and pane move at once) and after
   (one smooth scroll), at 1280 beside the list.
2. T2: a recording of the pinned heading's handover from Response headers to Response body to Timing, and of a collapse
   from the pinned heading deep in a body.
3. T2: a screenshot of the pinned heading with Copy body, beside the list and in the overlay at 960.
4. T3: a screenshot of the focus ring on a heading, light and dark theme, and a recording of clicking a heading and
   then moving the selection with the arrow keys.
5. T4: screenshots of the Logs pane for a Flutter error with its sections, beside the list and in the overlay, and a
   recording of scrolling through a long stack trace and message.
