# Details scrolling: requirements

Stage 1 of issue 7 (upstream issue 11). The user's decisions are in the issue's "Grilling answers" comment. This
document builds on issue 1 ([../1-details-panel/specs.md](../1-details-panel/specs.md)). Its shared `DetailsSplit` and the
narrow-window overlay (issue 4) land first and touch the same files. Every requirement here holds in both layouts.

Paths are under `crates/traceflare_app/src/` unless they say otherwise. "Pinned source" means the crates in
`Cargo.lock`: `gpui-pre` 0.3.12, `gpui-base`, `gpui-component` and `gpui-kit` 0.10.0. Each claim is marked **source**
(a cited line) or **inferred**. Nothing was built or run for stage 1. Stage 3 reproduced the cause with a test (see
"Confirm first with a failing test") and settled three points with the user ("Decisions after the design").

## Problem

The user's words: "in details view, when we have a scrollable view nested inside it like for example large respone
body, it has very weird scroll physics. it scrolls both at the same time, i think we should never have nested scrolling
for that, instead it will be fully expanded or fully collapsed. also we should be able to see a single sticky header on
top noting which view are view on right now which will give us easy access to collapsing/extending"

## Cause

1. **Network nests one scroll area in another.** The sections sit in `net-details-scroll`, a div with
   `overflow_y_scroll()` (source: `tools/network/details.rs:821-830`). Each captured body is a `uniform_list` (source:
   `details.rs:1085-1107`) inside a box of `row::LOG * min(count, BODY_ROWS)` with `BODY_ROWS = 24` (source:
   `details.rs:44`, `details.rs:1108-1112`). A `uniform_list` sets `overflow.y = Scroll` on itself (source: gpui-pre
   `elements/uniform_list.rs:31-32`).
2. **Every scrollable element under the pointer takes the whole wheel delta.** A scrolling element registers a
   `ScrollEvent` listener that acts in the bubble phase when its hitbox is in the mouse hit test. It adds the delta to its
   own offset and never calls `stop_propagation` (source: gpui-pre `elements/div.rs:3400-3446`). The hit test holds every
   hitbox under the pointer, not only the innermost one (source: gpui-pre `window.rs:822-824`). Only `occlude` removes
   the ones behind it (source: `window.rs:896-899`).
3. **So one wheel event moves both.** With the pointer over a body, the list and `net-details-scroll` each add the same
   delta. Each clamps to its own range at the next layout (source: gpui-pre `div.rs:2488-2543`; `uniform_list.rs:399-404`).
   While the list is mid-range, the lines move by twice the gesture: once inside the list and once with the pane. When
   the list reaches its end, only the pane moves (inferred from 2 and the clamps).
4. **A sideways swipe scrolls vertically.** Neither element scrolls on x, so a horizontal-only delta is applied to y
   (source: gpui-pre `div.rs:3424-3432`). This adds to the confusion over a body (inferred).
5. **Logs nests differently.** The Logs pane has no outer scroll area. Its shell is a fixed column (source:
   `tools/logs/details.rs:230-243`). The stack trace is a `uniform_list` capped at 10 rows (source: `details.rs:420-435`),
   and the message is a `uniform_list` that fills the rest of the height (source: `details.rs:437-451`). A wheel moves only
   the list under the pointer. The metadata never scrolls away, and in a short pane the message gets little or no height
   (inferred: `flex_1().min_h_0()` under `flex_none` siblings).

## Inner scroll areas today

The Requests, WebSockets and Errors tabs of Network share one details pane. `render_details` shows the selected
`HttpRecord` and does not branch on the tab (source: `tools/network/view.rs:776-777`, `details.rs:624-832`). A WebSockets
row is the handshake request, and the pane shows no socket frames (inferred: `details.rs` reads no `SocketRecord`).

| Pane | Section (id) | Kind | Cap | Content limits |
| --- | --- | --- | --- | --- |
| Network | all sections (`net-details-scroll`) | outer scroll area | none | header block above it stays fixed (`details.rs:679-764`) |
| Network | Request body (`net-request-body-lines`) | inner `uniform_list` | 24 rows | text, JSON or form preview of up to 1 MiB (`body.rs:10` `RENDER_MAX`); each line cut at 2,000 characters plus "…" (`body.rs:16`); hex dump 4 KiB, 256 lines (`body.rs:13`) |
| Network | Response body (`net-body-lines`) | inner `uniform_list` | 24 rows | same. A loaded full body may be stored up to 64 MiB (`details.rs:61-62`), but the preview still reads 1 MiB |
| Network | image preview (`net-body-image`) | not a scroll area | 320 px high (`layout::IMAGE_PREVIEW_MAX`) | decoded only up to 8 MiB (`details.rs:48`) |
| Network | image fallback (`net-body-image-fallback`) | not a scroll area, all rows built | 64 lines (`details.rs:51`) | |
| Network | Request and Response headers | not a scroll area, all rows built, rows wrap | 200 headers (`details.rs:46`) | "N more" note past 200 |
| Network | Overview, Error, Timing, Related | not scroll areas | Related: 5 log lines (`tools/related.rs:22`) | error text wraps |
| Logs | whole pane (`logs-details`) | no scroll area | | |
| Logs | Stack trace (`logs-details-stack`) | inner `uniform_list` | 10 rows | frame count not capped (inferred: none found in `traceflare_capture/src/ingest/flutter_error.rs`) |
| Logs | Message (`logs-details-lines`) | inner `uniform_list` | the rest of the pane | record text up to 1 MiB (`traceflare_store/src/logs.rs:17`); each line cut at 4,096 characters plus "…" (`tools/logs/model.rs:32`) |

Memory and Performance are out of scope.

## Requirements

Terms. The **pane** is `net-details` or `logs-details`. Its **fixed header** is the part above the scroll area: in
Network the method, URL, status, duration, Copy URL, Copy headers and Close (`details.rs:679-764`); in Logs the "Details"
row with Copy, Copy as JSON and Close (`logs/details.rs:329-349`). The **scroll area** is everything below it. A
**section** is a heading row plus its content. The **top edge** is the top of the scroll area.

### One scroll area

- **R1.** Each pane has exactly one element that scrolls vertically: its scroll area. No section contains a scroll area.
  Test: a wheel over any body line or stack line moves that line and its section heading by the same distance, which is
  the wheel delta unless the scroll area is at an end.
- **R2.** An expanded section shows all of its content in the scroll area's flow. A 10,000-line body or message scrolls
  as one with its section heading. Test: after scrolling, line `i` and line `i + 1` are `row::LOG` apart, and the
  distance from the heading to line `i` is the same at every scroll offset.
- **R3.** A collapsed section shows only its heading. The scroll area's height of content changes by the section's
  content height and by nothing else.

### Sections

- **R4.** Network keeps its sections and order: Overview, Error (only with an error), Request headers, Response headers,
  Request body, Response body, Timing, Related.
- **R5.** Logs gets collapsible sections with the same heading row as Network (chevron, title): Overview (Time, Level,
  Source, Logger, Run and the "Before TraceFlare connected" note), Related, then for a Flutter error Summary, Caused by
  widget (only with a widget or location) and Stack trace, then Message. The order is today's order.
- **R6.** Every section starts expanded. A section the user collapses stays collapsed for every request (Network) or
  log line (Logs) the user selects after, until the user expands it. Network and Logs keep separate collapsed sets.
  This is Network's behaviour today (source: `details.rs:161`, `details.rs:197-201`).

### The header at the top

- **R7.** At every scroll offset, exactly one heading row is at the top edge, and it names the **section in view**: the
  section whose box covers the top edge. Test (follows R8): at a series of offsets, exactly one heading, either the
  pinned copy or the section's own heading, has its top at the top edge, and its label is the title of the section
  whose bounds contain the top edge.
- **R8.** At offset 0, and when all content fits without scrolling, the heading at the top edge is the first section's
  own heading in its normal place. No second copy of it shows.
- **R9.** Handover. As the next section's heading reaches the pinned heading, it pushes the pinned heading up. The two
  never overlap, and once the next heading's top reaches the top edge it is the pinned heading. There is no animation.
  Test: at every offset, the pinned heading's bottom is at or above the next heading's top.
- **R10.** The pinned heading shows the same chevron, title and, for a body section, the same Copy body button as the
  section's own heading. A click on its chevron or title toggles that section.
- **R11.** The fixed header (title, Copy, Close) stays where it is, above the scroll area. The pinned heading sits under
  it and never covers it.

### Collapsing and expanding

- **R12.** Toggling a section keeps its heading at the same position on screen, whether it was pinned or in the flow,
  unless the new scroll range cannot reach that position; then the offset is clamped. So collapsing from the pinned
  heading deep in a body leaves that heading at the top edge with the next section right under it. Expanding it from
  there shows line 0 right under the heading.
- **R13.** Content above a heading the user toggles does not move.

### Scroll position

- **R14.** Selecting another request or log line puts the scroll area at offset 0. Collapsed sections stay collapsed (R6).
- **R15.** While the selection stays, a change in content height above the top edge does not move what is on screen.
  This covers a live request whose headers, body or timing arrive, a Related section that fills in, and a body preview
  that finishes rendering. Test: the in-view section's title and the screen position of the first visible line or
  heading are the same before and after the snapshot that adds the content. At offset 0 the view stays at 0.
- **R16.** When "Load full body" finishes, the body's section heading keeps its screen position if it was visible. If
  the top edge was inside that body's lines, the line index at the top edge is kept, clamped to the new line count. No
  frame shows the scroll area at another section while the new preview renders.
- **R17.** A changed session (`details_session_changed`) behaves as R14.

### Long lines

- **R18.** Lines wider than the pane stay as today: one row each, cut at the pane's edge with an ellipsis (source:
  `.truncate()` in `network/details.rs:1097` and `logs/details.rs:503, 531`), and cut at 2,000 characters (Network) or
  4,096 (Logs) before that. Copy body and Copy still copy the whole text. There is no sideways scrolling and no wrapping
  of body, message or stack lines. Headers, URL, error text and the Logs summary keep wrapping as today.

### Keyboard and accessibility

- **R19.** Every section heading is a Tab stop in pane order and shows the 2 px focus ring on keyboard focus
  (`layout::FOCUS_RING`). Enter and Space toggle it. Today the toggles take clicks only (source: no `focusable`,
  `tab_index` or `track_focus` in `network/details.rs`).
- **R20.** The pinned heading adds no Tab stop. When focus moves to a heading outside the visible part of the scroll
  area, the scroll area scrolls so that heading is fully visible below the pinned heading.
- **R21.** Each heading toggle carries its title as its label and its state as `expanded` (`aria_expanded`, source:
  gpui-pre `div.rs:1447`). The pinned heading carries the same label and state. Test: `ElementSnapshot::expanded()` and
  `label()` (source: gpui-base `test_support.rs:88`, `122`).
- **R22.** Esc with focus on a heading closes the details, as it does from the list. Opening the details still moves no
  focus (issue 1 specs §5).
- **R27.** A mouse click on text or on a section heading inside the Network or Logs details does not take the keyboard
  focus. If the list had focus before the click, it keeps it, so the arrow keys, j and k still move the selection and
  the details follow. A click on a heading still toggles its section, and keyboard users still reach and toggle the
  headings with Tab, Enter and Space (R19). This holds in the fixed header and in the scroll area, beside the list and
  in the overlay. The header buttons (Copy, Close) keep their current click behaviour. Performance's details are out of
  scope. Today a click anywhere in the pane moves focus to the pane (measured at stage 3: after a click on
  `net-details-url` or `details-time`, Down leaves the selection at row 3, in both tools and both layouts). Test: focus
  the list, click `net-details-url` (Logs: `details-time`), then a heading, pressing Down and j after each; the selection
  moves each time, and the heading's section toggled.

### Performance

- **R23.** An expanded body builds only the lines in the visible part of the scroll area, plus at most one screen of
  overscan. Fixture: a response body whose preview has the most lines the app renders, 1 MiB of text with one byte per
  line, so 1,048,575 lines (`RENDER_MAX`, `body.rs:10`, and `split_lines`). Same for a Logs message of 1 MiB
  (`MAX_RECORD_BYTES`) with one byte per line. Test at `WINDOW_MIN` and at 1800 x 1000, scrolled to the top, the middle
  and the end of the body: a thread-local counter in the line builder (like `ITEMS` in `logs/view.rs` and
  `RENDER_JOBS` in `network/details.rs:38-41`) counts lines built in one `render_frame`, and the count is above 0 and at
  most `2 * ceil(viewport height / row::LOG)`. A `try_find` over the first 400 line ids agrees.
- **R24.** Collapsing, expanding, a wheel step and a pinned-heading handover do no work proportional to the line count on
  the UI thread. Test: the same counter stays within R23's bound on each of these frames.
- **R25.** A release-mode budget test (name contains `budget`) scrolls through the R23 body by wheel and reports frame
  times against design §10.2: p99 at most 8.3 ms, no frame over 16.7 ms, UI-thread CPU per frame p99 at most 4 ms. It
  reports on CI and fails only with `TRACEFLARE_BUDGETS=strict`, like the existing budget tests.
- **R26.** Scrolling the pane does not rebuild the shell chrome: the title bar, the sidebar, the session strip and the
  tool's toolbar (render counters in `perf.rs`, as in `scrolling_the_table_rebuilds_neither_the_toolbar_nor_the_chrome`).
  The list beside the pane may re-render, as it does today. If the R25 budget test misses its limits, moving the list
  into a cached view of its own comes back as a task.

## Decisions after the design

The user settled these after stage 2 (issue comment "Stage 2 passed"):

- **R26 is narrowed to the shell chrome.** Scrolling the details already re-renders the list beside them today, so
  this is no regression. Measured at stage 3 on PR 8's head: six wheel steps over the pane re-render `NetworkView` or
  `LogsView` 12 times and, in Logs, build 384 list rows; the title bar, sidebar, strip and toolbars render 0 times.
- **R7's test follows R8**: at every offset exactly one heading, the pinned copy or the section's own, is at the top
  edge.
- **The 2 px larger gap between a heading and its content is accepted** (specs §2).
- **A click in the details keeps the list's focus (R27)**, in Network and Logs. Performance stays as it is.
- **Issue 13 lands before this work.** It takes everything the overlay covers out of the Tab order and may remove
  `overlay_tab_bindings`. Nothing here builds on those bindings.

## Confirm first with a failing test

The implementer writes these tests first and sees them fail on the base:

1. R1 in Network. **Confirmed at stage 3** on PR 8's head (95ed8f0): a response body of 200 lines, the window
   1280 x 1000 (pane beside the list) and 960 x 1000 (pane over the list), one wheel of -100 px over
   `net-body-line-2`. In both layouts `net-sec-response-body` moves 100 px and `net-body-line-10` moves 200 px. The
   test text is in [plan.md](plan.md), "The failing test".
2. R1 in Logs: a record with an error, 30 stack frames and a 200-line message at `WINDOW_MIN`. A wheel over
   `logs-details-stack` moves the stack and not `details-section-message`. Also read the message box height: the
   inference that it gets little or no height in a short pane is unconfirmed.
3. R14: the base keeps `net-details-scroll`'s offset across selections (inferred: element state keyed by id). The test
   shows whether it does.
4. R19: Tab from the list never reaches a section toggle on the base.
5. R23 counter at 1,048,575 lines before any change, as a baseline; the base passes it with its 24-row cap.

## Open questions

Each is resolved with an assumption the next stage can reverse. None is BLOCKING.

- **Q1. Which section is in view.** The one whose box covers the top edge, not the one filling most of the screen.
  Simple, and it matches the pinned heading.
- **Q2. Handover style.** Push (R9), as in most native lists. The alternative, an instant swap with a brief overlap, is a
  one-line change in the requirement.
- **Q3. Scroll on a new selection.** Back to the top (R14). Keeping the same section in view helps comparing responses of
  one endpoint, but it jumps when sections differ (Error present or not). Changes what the user sees.
- **Q4. Logs order and set.** Today's order (R5), with Related near the top. Network puts Related last. Changes what the
  user sees in Logs: the metadata now scrolls away and the message is no longer pinned to the pane's bottom.
- **Q5. Long lines.** Keep truncation (R18). Wrapping would break fixed row heights, which virtualization needs (design
  §9.3), and sideways scrolling would be a second scroll axis inside the pane.
- **Q6. Copy body in the pinned heading.** Yes (R10), so the user can copy without scrolling back up.
- **Q7. Sideways swipe.** GPUI maps a horizontal-only wheel to vertical scrolling (Cause 4). With one scroll area this is
  only mildly surprising; keep it.
- **Q8. Long URL.** A very long URL still wraps in the fixed header and takes height from the scroll area, as today.
- **Q9. Keyboard scrolling.** No Page Up, Page Down or arrow scrolling of the pane is added. Focus stays in the list, and
  j and k keep moving the selection.
- **Q10. Performance pane.** Its frame details are out of scope, as the user scoped the issue to Network and Logs.

## Out of scope

Memory and Performance panes, the split and overlay layout (issue 1 and issue 4), what the sections contain, body caps
and the body budget.
