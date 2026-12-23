# Details panel: requirements and analysis

Stage 1 of issue 1 ("Details panel is hidden in small windows and overflows when resized too far").
The user's answers (the "Grilling answers" comment) are decisions, not questions:

- Network, Logs and Performance, both the narrow layout and the resize overflow, one shared implementation.
- When list and details do not fit side by side, selecting an item opens the details over the list, with a close button.
- Keep the 960 x 600 minimum. The details are fully visible and usable at every size down to it.
- The divider stops at a limit. The panel never extends past the window's right edge.

Everything below was measured in GPUI test windows on the real shell (tokens: `DETAILS_MIN` 280,
`DETAILS_MAX` 640, `DETAILS_WIDTH` 380, `WINDOW_MIN` 960 x 600, `SIDEBAR_WIDTH` 208). The tool body is the
window width minus 208, so it is 752 px at the minimum. Widths are px. "Over" is the details pane's right edge
minus the window's right edge; above 0 means cut off.

## Reproduction results

Both symptoms reproduce. Network is affected at every size below 1594, Performance below 1029, Logs never.

**Symptom 1, details hidden in a small window.** Details open, window shrunk from 1600 wide (also checked: started small).

| Window | Network over (list / pane) | Performance over (list / pane) | Logs over (list / pane) |
| --- | --- | --- | --- |
| 1600 | 0 (1012 / 380) | 0 (1012 / 380) | 0 (1012 / 380) |
| 1400 | +191 (1006 / 378) | 0 (866 / 326) | 0 (866 / 326) |
| 1280 (app default) | +311 (1006 / 378) | 0 (780 / 292) | 0 (780 / 292) |
| 1100 | +491 | 0 (612 / 280) | 0 (612 / 280) |
| 1000 | +591 | +29 (541 / 280) | 0 (512 / 280) |
| 960 (minimum) | +631, pane starts at x=1214 and is entirely off screen | +69 (541 / 280) | 0 (472 / 280) |

- Network opened in the default 1280 x 800 window shows 66 of the pane's 380 px (+314). At 960 none of it, and the Close button is unreachable.
- Opening at 960 gives the same overflow as shrinking to 960 (Network +634, Performance +69, Logs 0). Growing back to 1600 restores 1012 / 380 in all three tabs.
- Below 960 (not reachable in the app, probed to 700): Network and Performance keep the same overflow; Logs keeps fitting (list 212, pane 280 at 700).
- Height is not an issue: the pane's bottom equals the window's bottom at every size.

**Symptom 2, "bigger on the other side, overflowing on the right".** Drag the divider far left, far right, left again, then resize the window.

| Case | Network | Performance | Logs |
| --- | --- | --- | --- |
| 1800 wide, drag far left | pane 640, **over +54**, list stays 1006 | pane 640, over 0, list 952 | pane 640, over 0, list 952 |
| 1600 wide, drag far left | pane 640, **over +254** | over 0 | over 0 |
| 1400 wide, drag far left | pane 640, **over +454** | over 0 (list 552) | over 0 (list 552) |
| Drag far right | pane stops at 280 on screen; still +94 at 1400 | stops at 280, list 912 | stops at 280, list 912 |
| 960 wide, drag far left | nothing moves, still +634 | list 181, pane 640, **over +69** | **list 112**, pane 640, over 0 |
| Left drag, then window to 960 | +894 | +69 (list 276, pane 546) | over 0 (list 252, pane 500) |
| Left drag, window to 960 and back to 1400 | pane 640, still +454 | pane 640 again, over 0 | pane 640 again, over 0 |

- Network is the user's symptom exactly: the list cannot shrink below 1006, so dragging left leaves the divider where it
  is and the pane grows to the right, past the window edge.
- Logs and Performance show the visible pane stopping at 640 and 280 (the tokens work). Two side effects remain:
  Logs lets the list shrink to 112 px (no floor for the list), and Performance overflows below 1029.
- Two more drags, or a drag after a window resize, behave the same as the first.

## Causes

**C1, the cause of every overflow: the page area never clips or shrinks.** The shell's `page-area` (`shell/mod.rs`, a
`flex_1` child of the window row, no `min_w_0`, no overflow clip) takes the smallest width its content allows. The split's
smallest width is the list's natural width plus the pane's minimum, so the whole page grows past the window and the right
edge cuts it. Evidence:

- The page element is wider than the window exactly when the split needs it: Network page 1383 to 1386 = list 1006 + pane 378 to 380
  at every window from 1400 down to 700; Performance page 821 = list 541 + pane 280 at every window from 1000 down to 700;
  Logs page equals the window at every width.
- The list's natural width differs per tool and is the only difference: Network 1006 (`COL_*` widths 72+180+360+64+80+80 plus
  `WATERFALL_WIDTH` 160 is 996; 1006 measured), Performance 541, Logs none (rows clip).
- Intervention (throwaway, reverted): adding `.min_w_0()` to `page-area` made over 0 in every measurement of the shrink, drag
  and below-minimum runs, for all three tabs. Network at 960 then gives list 472, pane 280.
- That intervention alone is not a fix: Network's table is then 512 wide at window 1000 but its column headers still reach
  x=964, past the list's right edge (720) and over the pane. The list must clip or scroll its own content.
  Stage 2 update: those headers sit inside the table's own sideways scroll area, which clips them. With the intervention
  the table scrolls sideways (measured, see specs.md §6), so the page-area change is the fix for C1.

**C2, a real defect, but not the cause of any overflow: the pane's stored width is not capped.** The lead about
`resize_panel_at_handle` in gpui-base 0.10.0 is confirmed in effect and wrong as the overflow cause. When the pane is dragged
beyond its maximum, the freed space goes to the pane without its `size_range` being applied, and each drag keeps adding:

- After dragging far left the state holds 1092 (window 1400), 1492 then 2192 (window 1800), 2479 (Network) against a 640 maximum.
  `details.width` copies it, since each `with_details` stores `sizes().last()`.
- The panel renders clamped at 640, so nothing shows until the window resizes: proportional rescaling then starts from the inflated
  number. Logs and Performance after a left drag and a resize to 960 give pane 500 and 546, list 252 and 276, where a capped
  640 would give a pane near 404.
- With C1's intervention in place the sizes were still inflated (1092, 2192) and over was still 0. So C2 does not move the pane
  past the window edge. It makes the pane wider and the list narrower than the user chose.
- `gpui-kit` is pinned with `=0.10.0` and upgraded only on purpose, so any fix for C2 lives in this repo.

**C3, no floor for the list during a drag.** Logs at 960, dragged far left: list 112 px. Nothing stops the list from becoming useless.

**Leads that did not hold or need a caveat.** `DETAILS_MIN` 280 and `DETAILS_MAX` 640 are honoured by the rendering in every
drag. `WINDOW_MIN` and `SIDEBAR_WIDTH` are only inputs (body 752). The three `with_details` copies in
`tools/network/details.rs`, `tools/logs/view.rs` and `tools/performance/details.rs` are identical in shape (same trap, same
stored width) but are not themselves the cause. Performance has no separate "open" flag: its pane exists while a frame is selected.

## Requirements

"Body" is the tool body below the tool's toolbar and tabs, as wide as the page (window minus 208). "List floor" is the
narrowest the list may be beside the pane: Network 640 (user decision on A1; the table scrolls sideways to reach the
columns that do not fit, R14), Performance 672 (its natural width: all columns unclipped; 541 was a wrong measurement, the nine columns add up to 672), Logs 472 (what it gets at the
minimum window beside a 280 pane; Logs has no natural width). "Fits" means body ≥ list floor + 280.

1. **Fit rule.** The tool shows list and pane side by side when the body fits, else the narrow layout (R6). Switch points by
   window width: Network 1128, Performance 1160, Logs none inside the app (always fits, 960 and up). The default
   1280 window is side by side in all three tools.
   Check: bounds of the pane and list at each switch width minus and plus 1.
2. **Nothing off screen.** At every window from 960 x 600 up, in either layout, after any sequence of drags and resizes, the right edge
   of the list, the pane and the overlay is at or left of the window's right edge, and so is every control inside the pane
   (Close, Copy).
   Check: read `bounds()` of `net-details`, `logs-details`, `frame-details` (and their close buttons) against the viewport.
3. **Divider limits.** Side by side, the pane is 280 to 640 wide and the list is at least its floor (Network 640 even though its
   columns need about 1006; the rest is reached by sideways scrolling, R14). Dragging left stops at the smaller of 640
   and body minus list floor; dragging right stops at 280. Pointer movement beyond a limit changes nothing, and the divider
   is exactly where it stopped.
   Check: drag far left, far right, left again, in windows 960, 1100, 1280, 1600, 1800, wherever the tool is side by side
   (Network from 1280, Performance from 1100, Logs at all five).
4. **No inflated width.** The width the app remembers is always 280 to 640. After a far drag and a window resize (down and
   back up) the pane is the width the user last set, clamped to what fits, never wider because of earlier drags.
   Check: far-left drag at 1400 (Network and Performance also at 1800), resize to the smallest side-by-side width (Logs 960,
   Network 1128, Performance 1160), resize back: pane returns to the width at the end of the drag, and at the small width it
   is within 280 to 640 with the list at or above its floor.
5. **Same limits in all three tools**, from one implementation. The list floors and the pane limits are tokens, not copies in each file.
6. **Narrow layout.** When the body does not fit, opening the pane (same triggers as today, R9) shows it over the list, covering
   the area the split uses, as wide as the body (assumption A3), with a visible Close button. The list underneath keeps its
   scroll offset and selection.
   Check: window 960 and 1127 in Network, 960 and 1159 in Performance: pane bounds equal the body bounds.
   The covered list shows nothing through the overlay: Performance's chart tooltip is not drawn over it.
7. **Crossing the width.** Window resize across the switch width, either way, changes layout only. Selection, open state, scroll
   offset and the remembered width are unchanged. A pane that was open stays open (side by side or overlay).
   Check: open, resize across, read `details_open()` / selection / pane id; resize back, pane width equals the width before.
8. **Close.** The Close button and Esc close the overlay. Esc order is unchanged: Network and Logs close the pane, then clear the selection, then the range
   (test `escape_closes_details_then_clears_selection_then_range`, `escape_closes_details_first`). In Performance the
   pane exists while a frame is selected, so Close and the first Esc clear the selection and keep the range, as they do side by side.
   After closing the list is visible at the full body width and has the keyboard focus, also when it shows its empty state (a Performance filter that matches nothing). A pane that closes while it holds the focus (Esc on one of its controls) gives it back to the list.
9. **Triggers are unchanged at every width.** Network and Logs: Enter, double-click, cross-links. Performance: selecting a frame.
   A single click in Network or Logs only selects (measured: pane absent after click and after Down, present after Enter).
10. **Nothing selected.** The narrow layout shows only the list, at full body width, no overlay and no placeholder. Side by side,
    Network and Logs keep today's placeholder when the pane is open with no selection.
11. **Keyboard focus.** Opening the overlay does not move focus off the list, so Up, Down, j, k and Esc act as they do side by side
    and the overlay follows the selection. Tab from the list reaches the controls in the pane's header row, in both layouts: Copy URL, Copy headers and Close (Network), Copy, Copy as JSON and Close (Logs), Close (Performance). Each is a tab stop with a focus ring on keyboard focus only, and Enter and Space activate it. While the overlay is open, Tab from a covered control goes to the first pane control and Shift+Tab goes to the last. Both then cycle within the overlay. Side-by-side Tab follows the normal window order. Resizing across the switch keeps pane focus on a live target so Esc works immediately. Opening and resizing preserve focus in search fields, the palette, and dialogs. After Close (button or Esc) focus is on the list.
12. **Both themes, reduced motion, and tokens.** No hard-coded values (design-language.md); the overlay follows the existing
    motion token and reduced-motion rule.
13. **Tests.** GPUI layout tests per tool at 960 x 600, 1280 x 800 and one wide size for R1 to R10 and R14, with the drag and resize sequences above.
14. **Every Network column is reachable.** Whenever the Network list is narrower than its columns (side by side at any
    width, or with no pane open in a window below about 1214), the table scrolls sideways to its last column (Waterfall).
    Header and rows move together, and nothing is drawn past the list's right edge.
    Check: 960 x 600 with no pane, and 1280 x 800 with the pane open: scroll sideways to the end; the Waterfall header and
    a row's Waterfall cell share the same left edge, and both lie inside the list's bounds.

## Out of scope

- The Memory tabs' fixed `.w(DETAILS_WIDTH)` pane (`leaks_tab.rs`, `classes_tab.rs`, `snapshot_tab.rs`): outside the chosen scope. Not measured.
- Changing the 960 x 600 minimum, the sidebar width, or the Network table's columns.
- Upgrading `gpui-kit`. Fixing gpui-base itself.
- Pane contents, Related links, other tabs of Network or Performance (Memory, CPU) beyond the split.

## Open questions

None is BLOCKING. Each has an assumption that changes one constant or one branch.

- **A1, list floors. Settled by the user:** Network's floor is 640, so Network uses the overlay below a 1128 window and is
  side by side at 1128 and above, the default 1280 included. The Network table scrolls sideways to reach columns that do
  not fit (R14). Performance keeps its natural width, 672.
- **A2, Logs floor.** Assumed 472, so Logs never narrows inside the app but the shared code still supports it. Raise it to narrow Logs.
- **A3, overlay size.** Assumed full body width. Alternative: 640 at most, right-aligned.
- **A4, single click.** The user wrote "selecting an item opens the details". Assumed the same trigger as side by side (Enter or double-click in Network and Logs, selection in Performance), because a single-click overlay would cover the list the user is scanning. Reversible: open on select in the narrow layout only.
- **A5, Performance overlay.** Assumed to cover the frame chart as well as the table, so the area equals the split's. Alternative: cover the table only.
- **A6, C2 fix location.** R4 states the behaviour; where to cap the width (app state or a clamp after each drag) is for the design stage.

## Reproduction snippet

Throwaway tests, not committed. Pattern (from `docs/kb/testing.md`), with two facts that cost time:
a test window starts at 1920 x 1080, and Network and Logs scroll to the last row, so click the last row (`("row", 19)` of 20), not row 0.

```rust
let (shell, cx) = open_shell_snapshot(cx, snap);
cx.simulate_resize(size(px(1400.), px(800.)));        // before opening the tool
press(cx, "cmd-4", "ctrl-4");                         // Network; Logs "cmd-5"; Performance dispatch ShowPerformance
frame(cx);                                            // 4 x (render_frame + run_until_parked)
cx.update(|w, cx| w.click(("row", 19usize), cx));     // Logs: "log-row-0"
cx.simulate_keystrokes("enter");                      // Performance: the click is enough
// divider: drag from the pane's left edge; read pane/list/page bounds and the viewport
let e = window.find("net-details");                   // "logs-details", "frame-details"
window.drag(point(e.bounds().left(), e.bounds().center().y), point(px(250.), y), cx);
let over = e.bounds().right() - window.viewport_size().width;
```

`net-split`, `logs-split`, `perf-split` and the panels carry no `.test_support()`, so the pane (`*-details`) and list
(`net-list`, `logs-list`, `frames-table`) stand in for them; the page is `tool-page-<slug>`. The remembered widths are
`ResizableState::sizes()`, which a temporary `println!` in each `with_details` exposed.

## Loop 1 flags

Raised by stage 5 on T2 (PR 8) and confirmed against the source. Each says what broke and where.

1. **Tab never reaches the pane's controls (R11).** `action_button` (`network/details.rs`), `button` (`performance/details.rs`) and Logs' header button are plain divs with `on_click`: no tab stop, no focus ring, no Enter or Space. Tab from the list never reached Close in any tool. The app's other buttons are `gpui_kit` `Button`s (`logs/toolbar.rs`, the monitor panel), which draw the library's focus ring (3 px; the 2 px `layout::FOCUS_RING` is used by no code). The covered list, chart and filter were also tab stops under the overlay.
2. **Chart tooltip over the overlay (R6).** Hover a Performance frame bar and click it without moving the pointer in the overlay layout: `hover` stays set, and the tooltip is a `deferred` draw, so it is painted above the overlay (`performance/view.rs` `render_frames`, `frame_chart.rs`).
3. **Dead focus after Close (R8).** With a table filter that matches nothing, select a frame in the chart, then Close: `FramesList` draws its empty state without tracking the table's focus handle, so focus lands on an element that is not in the tree and the keys stop (`performance/frames_table.rs`). Esc in the filter field sends focus to the same handle.

## Loop 2 flags

1. **Tab reaches the covered filter (R11).** At 960 px in Performance, Tab from the chart or frames table, or Shift+Tab from the table, can focus the filter under the overlay.
2. **Resize strands focus and leaves a trap active (R11).** Focus Close, then widen from overlay to side by side. In all three tools Esc stops working, and later Tab stays in the side-by-side pane.
