# Details panel: design

Stage 2 of issue 1. It meets [requirements.md](requirements.md) (R1 to R14). The code does not exist yet; names below are
proposals for the plan stage. Paths are under `crates/traceflare_app/src/` unless they say otherwise. "Pinned source"
means the crates in `Cargo.lock`: `gpui-base`, `gpui-component` and `gpui-kit` 0.10.0, `gpui-pre` 0.3.12.

Each claim is marked **spike** (measured in a throwaway GPUI test on the real shell, then reverted), **source** (a cited
line in the pinned crates or this repo) or **inferred**.

## Summary

- `shell/mod.rs`: `page-area` gets `.min_w_0()`. That alone stops every overflow and lets the Network table scroll
  sideways (R2, R14).
- A new `tools/details_split.rs` holds `DetailsSplit`, a plain struct that each of the three views owns. It replaces the
  three `with_details` copies, chooses between side by side and overlay, and owns the `ResizableState` (R1, R3 to R7).
- The pane panel becomes `.fixed()`, the list panel gets `.size_range(floor..)`, and a drag-end handler writes a clamped
  width back into the state. gpui-kit stays pinned (R3, R4).
- The layout is chosen in `render` from the window's width minus an inset measured at the last prepaint. There is no
  extra frame on resize, and no render loop (R1, R7).
- The narrow layout puts the existing pane element over the list in an absolutely positioned, mouse-blocking layer that
  fades in over `motion::OVERLAY` (R6, R8, R11, R12).
- Three list-floor tokens, three overlay ids and three body ids. No other new tokens.

## 1. Shared implementation (R5, R1, R3, R4, R6, R7, R10)

### Where it lives

`tools/details_split.rs`, beside the other cross-tool module `tools/related.rs`. It is declared in `tools/mod.rs`.

### Types and signatures

```rust
/// Ids of one tool's split. Static so that a render allocates nothing.
#[derive(Clone, Copy)]
pub(crate) struct SplitIds {
    pub split: &'static str,   // "net-split" | "logs-split" | "perf-split" (unchanged)
    pub body: &'static str,    // "net-body" | "logs-body" | "perf-body" (new)
    pub overlay: &'static str, // "net-details-overlay" | "logs-details-overlay" | "frame-details-overlay" (new)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    SideBySide,
    Overlay,
}

/// Side by side when the body holds the list at its floor plus the narrowest pane (R1).
pub(crate) fn layout_for(body: Pixels, floor: Pixels) -> Layout;

/// A list beside a details pane the user can resize, or the pane over the list when the two do not fit.
pub(crate) struct DetailsSplit {
    ids: SplitIds,
    /// The list's floor token (`layout::NET_LIST_MIN` and so on).
    floor: Pixels,
    /// Drives the divider. Holds the remembered pane width, kept within DETAILS_MIN..=DETAILS_MAX between drags.
    state: Entity<ResizableState>,
    /// Window width minus body width, measured at the last prepaint; `None` before the first one.
    inset: Rc<Cell<Option<Pixels>>>,
    _resized: Subscription,
}

impl DetailsSplit {
    pub fn new<V: 'static>(ids: SplitIds, floor: Pixels, window: &mut Window, cx: &mut Context<V>) -> Self;

    /// The layout this frame uses (§3). Callers ask before they build a placeholder pane (R10).
    pub fn layout(&self, window: &Window) -> Layout;

    /// `list` alone, beside `pane`, or under `pane`, by `layout`.
    pub fn render<V: 'static>(
        &self,
        list: AnyElement,
        pane: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> AnyElement;
}
```

### State it owns

The `ResizableState` entity, its drag-end subscription and the measured inset. Nothing else. Open state, selection,
pane contents and focus stay in each tool, where they are today. The remembered width is `state.sizes()[1]`, and before
the first side-by-side frame it is `layout::DETAILS_WIDTH`, which is passed as the pane's initial `.size()`. There is no
mirror field, so the three `width` / `details_width` fields and the three `split_sub` / `_split_sub` fields go away.

`new` runs in each view's constructor. All three already take `window` (`NetworkView::new`, `LogsView::new` and
`PerformanceView::new`). The lazy `Option<Entity<ResizableState>>` creation in each `with_details` goes away.

### What each tool passes in

| Tool | `ids` | `floor` | `list` | `pane` |
| --- | --- | --- | --- | --- |
| Network | `net-*` | `layout::NET_LIST_MIN` (640) | the `net-list` div with the `DataTable` (unchanged, keeps its Esc capture) | `render_details(cx)` while `details.open && !filtered.is_empty()`. When `split.layout(window) == Overlay` and nothing is selected, pass `None` (R10). |
| Logs | `logs-*` | `layout::LOGS_LIST_MIN` (472) | `list_area(body, cx)` (unchanged) | `render_details(cx)` while `details_open`, with the same `None` rule for no selection (R10) |
| Performance | `perf-*` | `layout::FRAMES_LIST_MIN` (672) | `main` (frame chart, table and tooltip), wrapped as today in `size_full().flex().flex_col()` | `self.pane.clone().cached(size_full)` while `details.is_open()`. That is "a frame is selected", so there is never a placeholder. |

Each tool's `with_details` is deleted, and the call site becomes `self.split.render(list, pane, window, cx)`. Network's
`render` already has `window`. Logs' and Performance's `with_details` callers are in `render`, which has it too.
Performance keeps its outer `div().flex_1().min_h_0().w_full()` wrapper around the result.

### Render structure

```
div#<body>  relative, size_full, min_w_0, test_support
├── canvas  absolute, size_full: prepaint records the inset (§3)
└── one of:
    list                                       pane None
    h_resizable#<split> with_state(state)      SideBySide, pane Some
    ├── resizable_panel().size_range(floor..Pixels::MAX)                       list
    └── resizable_panel().size(DETAILS_WIDTH).size_range(DETAILS_MIN..max).fixed()   pane
    list, then div#<overlay> (§5)              Overlay, pane Some
```

`max` is `(body - floor).clamp(DETAILS_MIN, DETAILS_MAX)`, with `body` from §3.

## 2. The page-area fix and its effect on other pages (C1, R2, R14)

`shell/mod.rs`, in `MainWindow::render`, the `page-area` div: add `.min_w_0()`. Nothing else in the shell changes. Neither
`overflow_hidden()` nor a `min_w_0()` on `net-list` is needed. Both were tried in the spike, and with `page-area`'s
`min_w_0()` alone the numbers were the same.

Why it works (source): `page-area` is a `flex_1` row child with an automatic minimum width, so it grew to its content's
minimum. With `min_w_0` it is always the window minus the sidebar, and each page's content lays out inside that.

Measured effect, page width before and after, in px (spike, test platform):

| Page | 960 before | 960 after | 1280 before | 1280 after |
| --- | --- | --- | --- | --- |
| Timeline | 752 | 752 | 1072 | 1072 |
| Performance, no frame selected | **821** | 752 | 1072 | 1072 |
| Memory (no heap data) | 752 | 752 | 1072 | 1072 |
| Network, no pane | **1005.5** | 752 | 1072 | 1072 |
| Logs | 752 | 752 | 1072 | 1072 |
| Settings | 752 | 752 | 1072 | 1072 |
| Start page | 752 (after) | | | |

- Timeline, Memory, Logs, Settings and the start page do not change. Their content already fits.
- Performance at 960 with no frame selected was 69 px too wide, and its right edge was cut off. It now fits. That is a
  side benefit.
- Network with no pane at 960 was 1005.5 wide, so the Size and Waterfall columns were off screen with no way to reach
  them (sideways scroll maximum 0). It is now 752 with a sideways scroll maximum of 253.5. This is R14's "no pane" case.
- Not measured: the Memory tabs with heap data. Their fixed `w(DETAILS_WIDTH)` pane is out of scope. With the fix, their
  list shrinks instead of the page growing past the window. Inferred to be no worse, because before the fix the same
  content was cut off by the window edge. The plan stage adds one 960 px measurement with a heap fixture so this is
  confirmed, not assumed.

## 3. Knowing the body width at render time (R1, R2, R7)

**Decision.** In `render`, `body = window.viewport_size().width - inset`, where `inset` is the last measured
`viewport width - body width`, or `layout::SIDEBAR_WIDTH` before the first measurement. The `canvas` child of `<body>`
measures it during prepaint and stores it in the `Rc<Cell<_>>` without a notify. It notifies the view only when the
measured inset would have chosen a different layout. That notify is deferred with `window.defer(...)`, as gpui-base does
for the same reason (`gpui-base resizable/panel.rs:186-199`: a notify raised during a draw schedules no frame).

Why the window width and not only a measurement: a measurement is one frame late. A view that lays out from the last
measured width shows the wrong layout for one frame each time the window crosses a switch width. That is the visible
flicker the brief rules out. The inset is the part that does not change during a resize, so the current frame's
viewport plus the last frame's inset gives this frame's body width exactly.

Why not only `viewport - SIDEBAR_WIDTH`: on Linux, `window_border()` (used in `shell/mod.rs` for Linux) insets content by
`SHADOW_SIZE` 20 plus `BORDER_SIZE` 1 on each untiled side under client-side decorations
(source: `gpui-component window_border.rs:12-15, 91-142`). That would shift the switch by up to 42 px and cut the pane off
in that band. The measured inset absorbs it.

Evidence:

- **Source.** A window resize re-renders every view, cached ones included. `Window::bounds_changed` calls `refresh()`
  (`gpui-pre window.rs:3003-3008`), and a cached view is reused only when `!window.refreshing`
  (`gpui-pre view.rs:558`). So `render` always sees the new viewport on the resize frame.
- **Spike.** In the patched Network view the body was computed from the viewport in `render`. After each
  `simulate_resize` to 1200, 1128, 1400, 1800 and back, the first rendered frame already had the final list and pane
  widths. A second frame changed nothing, and `page-area` equalled `viewport - 208` at every width.
- **Inferred.** There is no render loop because the body width does not depend on the layout. `<body>` is `size_full`
  inside a column whose width is the page's, and `page-area` no longer grows with its content (§2). A layout change
  therefore never changes the next measurement.

**First frame.** Before any prepaint the inset is `SIDEBAR_WIDTH`. That is exact on macOS, on Windows and on Linux with
server-side decorations or a maximized window. In the one remaining case (Linux, client-side decorations, not tiled, first
paint of that tool) the layout can be wrong for one frame. In that band the pane is cut off by up to 42 px for that frame,
then the deferred notify corrects it. Precedent: the session strip already lays out from the viewport until its first
measurement (`shell/strip.rs:208-213`).

## 4. Divider limits and the remembered width (R3, R4, C2, C3)

Facts from the pinned source (`gpui-base resizable/mod.rs`, `panel.rs`):

- A drag calls `resize_panel_at_handle(0, pointer.x - list.left)` (`panel.rs:482-503`). It clamps only the dragged panel
  (index 0, the list) to its `size_range` (`mod.rs:324-325`). When the list shrinks, the pane receives the freed space
  without its own maximum (`mod.rs:363`). That is C2.
- A panel renders with `flex_basis(size.min(range.end).max(range.start))` and `min_w` / `max_w` from its range
  (`panel.rs:352-374`), so the visible width is always clamped. Only the stored number inflates.
- `Resized` is emitted only from `done_resizing`, on mouse-up and at the end of `resize_panel` (`mod.rs:277-280`,
  `panel.rs:508-520`, `mod.rs:90`).
- Without `.fixed()`, a container resize rescales all panels proportionally (`mod.rs:384-435`) and needs a deferred
  settling frame (`panel.rs:186-199`). With `.fixed()` the pane keeps its stored size, the list takes the rest
  (`mod.rs:400-433`), and the first frame of a resize already has the final size (`panel.rs:375-378`).
- `resize_panel(ix, size, window, cx)` is public. For the last panel it resizes the previous one, so the pane gets the
  difference (`mod.rs:71-91`).

**Design.**

1. **List floor (R3, C3).** The list panel gets `.size_range(floor..Pixels::MAX)`. A drag clamps the list to the floor
   (`mod.rs:324-325`), and the render sets `min_w(floor)`.
2. **Pane range at render (R3, R2).** The pane panel gets `.size_range(DETAILS_MIN..max)` with
   `max = (body - floor).clamp(DETAILS_MIN, DETAILS_MAX)`. Side by side, `body ≥ floor + DETAILS_MIN`, so list plus pane
   never exceed the body.
3. **`.fixed()` on the pane (R4, R7).** It keeps the user's width across window resizes, and the list absorbs the change. The
   proportional rescale would change the pane on every resize, which breaks "the width the user last set". The old
   `.flex_none()` is dropped, because `.fixed()` sets grow and shrink to 0 after the basis.
4. **Clamp at drag end (R4).** The subscription (`cx.subscribe_in(&state, window, ...)`) handles `Resized`. It computes
   `kept = stored.clamp(DETAILS_MIN, (container - floor).clamp(DETAILS_MIN, DETAILS_MAX))`. If `stored != kept`, it calls
   `state.resize_panel(1, kept, window, cx)`. That emits `Resized` again, the stored width then equals `kept`, and the
   handler returns. The handler needs no access to the view, so the closure ignores it.

During a drag the stored pane width can briefly exceed 640. That is harmless. The visible pane is clamped, and the
stored width stays `container - pointer position`, so the divider follows the pointer again exactly when the pointer
comes back past the limit (R3, "exactly where it stopped"). Inferred from `mod.rs:331-364`, and consistent with the spike's
far-left then far-right drags.

The clamp lives in this repo, in `DetailsSplit`, and needs no change to gpui-kit.

Evidence (spike, Network patched as above, 20 requests, px):

| Step | List | Pane | Stored sizes | Over |
| --- | --- | --- | --- | --- |
| 1400, open | 812 | 380 | 812, 380 | 0 |
| 1400, drag far left | 640 | 552 | 640, 552 | 0 |
| resize 1200, first frame = settled | 640 | 352 | 440, 552 | 0 |
| resize 1128 | 640 | 280 | 368, 552 | 0 |
| resize 1400 | 640 | 552 | 640, 552 | 0 |
| 1400, drag far right | 912 | 280 | 912, 280 | 0 |
| 1800, drag far left: stored 952, corrected to 640 by `resize_panel` | 952 | 640 | 952, 640 | 0 |
| resize 1200 | 640 | 352 | 352, 640 | 0 |
| resize 1800 | 952 | 640 | 952, 640 | 0 |

The drag-end log showed two `Resized` events for the 1800 drag (952, then 640) and one for each of the others. The
second event does nothing, so there is no loop.

## 5. The overlay (R6, R8, R9, R10, R11, R12)

**Element.** In `Overlay` with a pane, `<body>` holds the list at full width, then:

```rust
div()
    .id(ids.overlay).test_support()
    .absolute().inset_0()   // covers exactly the area the split would use (A3, A5)
    .occlude()              // blocks clicks, hover and wheel to the list underneath
    .child(pane)
    .with_animation(ids.overlay, Animation::new(motion::OVERLAY).with_easing(cubic_bezier(EASE_OUT)), |el, t| el.opacity(t))
```

- **Pane element.** The tools pass the same pane they pass side by side: `net-details`, `logs-details`, the cached Performance
  pane with `frame-details`. Each already has a Close button: `net-details-close` (`network/details.rs:759`),
  `logs-details-close` (`logs/details.rs:344`), `details-close` (`performance/details.rs:634`). No new Close control is
  needed (R6). The pane's `surface` background and left border come from its own styling, so both themes already work.
- **The list underneath** stays rendered, so its scroll handles (in `TableState` and the Logs view) and selection are
  untouched (R6, R7). `occlude` is the same blocking the title bar uses (`shell/title_bar.rs:72`). Source:
  `gpui-pre elements/div.rs:1294-1300`.
- **Precedent.** The frame HUD is an absolutely positioned layer inside `page-area` (`traceflare_ui/src/hud/mod.rs:234`).
  The overlay is the same kind of element, scoped to the tool body.
- **Motion (R12).** A 200 ms ease-out fade on first appearance only. The animation state is keyed by the overlay id, so
  selection changes inside an open overlay do not replay it. That respects "never animate data redraws". `with_animation`
  renders the end state when `cx.reduce_motion()` is set (source: `gpui-pre elements/animation.rs:76-82, 407-414`), and the
  app already syncs that flag from the OS (`traceflare_ui/src/os.rs:60`). Closing is instant. GPUI has no exit
  animation, and side by side has none either. This is the app's first use of `with_animation`.
- **Focus (R11).** Opening moves no focus. Enter in the list or a frame selection opens the overlay, and focus stays on
  the list, which is still in the tree. So Up, Down, j, k and Esc reach the same handlers as side by side, and the pane
  re-renders for the new selection.
  The header-row controls are `gpui_kit` `Button`s, as in `logs/toolbar.rs`: a tab stop, the library's focus ring on
  keyboard focus only, Enter and Space. From the covered body, Tab enters at the first control and Shift+Tab at the last.
  From anywhere else, Tab and Shift+Tab step past everything the overlay covers, so no covered element is a tab stop
  while it is open.
  Inside the overlay, gpui-base cycles focus within the pane. The trap handle belongs to the open overlay and expires
  when the pane closes or switches to side by side. Header buttons keep their focus handles across both layouts, so
  the same button keeps focus after a resize and the palette can return focus to it.
- **Esc (R8).** Unchanged. Network's `capture_action` on `net-list` closes the details first (`network/view.rs:763-768`).
  Logs closes through the shell's `ClearSelection` handler (`shell/mod.rs:625`, `close_logs_details`). Performance's first
  Esc clears the frame selection, which closes the pane.
- **Close (R8).** Each Close handler also moves focus back to the list. The handler gets `window` from `on_click`:
  Network calls `focus_table(window, cx)`, Logs focuses its list's focus handle, and Performance focuses the frames table.
  This applies at every width, because a clicked button can hold the focus, and when it disappears focus would be on
  nothing. Whether the click moves focus today is not verified. The test asserts the end state, so it covers both cases.
  A control now takes the focus by Tab, so `DetailsSplit::render` also takes the list's focus handle: when the pane goes
  while it holds the focus (Esc on a control), the list takes the focus.
- **Tooltip (R6).** Performance's chart tooltip is a `deferred` draw above everything, so it is not built while the
  overlay covers the list. A click that opens the overlay leaves `hover` set, because no mouse move reaches the chart.
- **Empty list (R8).** `FramesList`'s empty state tracks the table's focus handle, so focus sent to the list is on screen.
- **Triggers (R9).** Unchanged. `DetailsSplit` only lays out what the tool passes.
- **Nothing selected (R10).** In `Overlay`, Network and Logs pass `None` when no row is selected, and the list shows at
  full width. Side by side keeps today's placeholder.

## 6. Sideways scrolling of the Network table (R14, R3)

No new code is needed. The pinned `DataTable` already scrolls sideways once the page area can shrink (§2).

- **One shared scroll handle.** The header row is an `overflow_scroll()` element tracking `horizontal_scroll_handle`
  (`gpui-component table/state.rs:2178-2183`). The rows use `with_scroll_handle(&self.horizontal_scroll_handle)`
  (`state.rs:2525`). Header and rows therefore have one offset and stay aligned.
- **A horizontal scrollbar** is shown by default (`table/data_table.rs:52`, `scrollbar_visible: Edges::all(true)`). Network
  does not turn it off (`network/view.rs`, `DataTable::new(...).bordered(false).with_size(...)`).
- **Column virtualization.** Only columns inside the viewport plus 200 px are built (`state.rs:2036-2080`), so a narrow
  list builds fewer cells. Vertical virtualization (`uniform_list`) is unchanged.
- **The waterfall column** is the last column, 160 px (`layout::WATERFALL_WIDTH`). Its bar is positioned in fractions of
  its own cell (`network/table.rs:221-228`), so sideways scrolling moves the whole cell and does not change the bar.
  Pending requests still notify the table to grow their bars, as today.
- **Spike.** Sideways maximum: 253.5 at 960 with no pane; 363.5 at 1280 beside a 430 pane; 53.5 at 1800 beside a 640 pane;
  0 at 1800 beside 552. A wheel of -300 or -1000 px stopped at the maximum. The offset was kept across window resizes and
  clamped to the new maximum: -363.5 at 1280, then -243.5 at 1400.

Performance's frames table is the same component. Its floor of 672 equals its natural width (the first spike's 541 was a wrong measurement), so it does not need to
scroll side by side. In the overlay layout the list is never narrower than 752.

## 7. New tokens and test seams (R5, R13)

**Tokens** (`traceflare_ui/src/tokens.rs`, `layout`, each with a pinning assertion in its `tests` module):

| Token | Value | Meaning |
| --- | --- | --- |
| `NET_LIST_MIN` | 640 | Network list floor (A1, user decision) |
| `FRAMES_LIST_MIN` | 672 | Performance list floor: the frames table's natural width |
| `LOGS_LIST_MIN` | 472 | Logs list floor |

`DETAILS_MIN`, `DETAILS_MAX`, `DETAILS_WIDTH`, `SIDEBAR_WIDTH` and `motion::OVERLAY` / `EASE_OUT` are reused. There
are no new colours.

**Ids with `.test_support()`** (new): `net-body`, `logs-body`, `perf-body`, `net-details-overlay`, `logs-details-overlay`,
`frame-details-overlay`. Existing ones the tests use: `net-details`, `logs-details`, `frame-details`, `net-list`,
`logs-list`, `frames-table`, the three Close ids, and `tool-page-<slug>`. The `h_resizable` group is a `RenderOnce`
component. Its bounds equal `<body>` side by side, so the tests read the body.

**Seams.**

- `layout_for(body, floor)` is pure. A unit test checks `floor + DETAILS_MIN` minus 1, exact, and plus 1 for each tool
  token, and that the window switch widths are 1128, 1160 and 960 (R1).
- A test binds `FRAMES_LIST_MIN` to the columns. With the Performance list at exactly its floor, the frames table's
  sideways maximum is 0, so all columns show.
- Shared test helpers in `test_support.rs`: `drag_divider(cx, pane_id, to_x)`, which grabs the pane's left edge as the
  spike did, and `bounds_of(cx, id)`. Each tool's tests use them at 960 x 600, 1280 x 800 and 1800 x 1000.
- R2 reads `bounds()` of the pane, the overlay and the Close button against `window.viewport_size()`, after the drag and
  resize sequences.
- R4 and R7 assert observable bounds after a resize down and back up, not `ResizableState` internals.
- R14 reads `table.horizontal_scroll_handle.base_handle().max_offset()` and the offset after a `ScrollWheelEvent`.
  Network's test module already reads `table` (`network/view.rs:116`).
- No flicker: after `simulate_resize` across a switch width, render one frame, read the layout, render again, and assert
  nothing changed.
- Performance budgets: a test in the style of `resizing_the_window_rebuilds_the_strip_for_the_new_width` asserts that
  crossing a switch width does not rebuild the title bar, sidebar or toolbar (`perf.rs` counters). Removing the
  proportional rescale removes gpui-base's settling frame, so resize cost per step does not rise (inferred).

## 8. Rejected alternatives

- Lay out from the measured body width only: one frame late, so it flickers at every switch crossing (§3).
- `viewport - SIDEBAR_WIDTH` only: off by up to 42 px under Linux client-side decorations, which cuts the pane off (§3).
- Keep the proportional rescale (no `.fixed()`): the pane drifts with every window resize, which breaks R4, and it needs
  a settling frame.
- Clamp only a mirror `width` field and leave the state inflated: two sources of truth, and an inflated pane larger than
  the container stops `adjust_to_container_size` from running (`mod.rs:417-420`).
- Our own divider instead of `ResizableState`: more code for the same limits.
- Patch, fork or upgrade gpui-kit: out of scope, and the dependency is pinned.
- `min_w_0` on each tool's list instead of `page-area`: leaves Performance and Network without a pane still too wide.
  The spike shows `page-area` alone suffices.
- `overflow_hidden` on `page-area`: not needed, because page widths are exact without it.
- `DetailsSplit` as its own entity: adds an entity and notify plumbing, where a struct field with one subscription
  suffices.
- Pass a `Pane::Placeholder` variant instead of `layout()`: one more type for a single `if` in two tools.
- A separate overlay pane component: the same pane element works in both layouts.
- A 640 px right-aligned overlay (A3 alternative) and an overlay over the table only (A5 alternative): kept the stage 1
  assumptions, one line each to change.
- Pin Network's first column during sideways scrolling: not asked for. The table supports it (`col_fixed`) if wanted later.

## Risks

- **Linux first frame** (§3): a one-frame wrong layout is possible only on Linux with client-side decorations on that
  tool's first paint. It is corrected on the next frame.
- **Memory tabs with data** (§2): not measured. Inferred to be no worse. The plan stage adds a measurement.
- **`with_animation` is new to the app.** Its reduced-motion path is library behaviour (cited). A test with
  `cx.set_reduce_motion(true)` checks that the overlay appears at full opacity in one frame.
- **Close focus**: not verified today. The design sets focus explicitly, and the test asserts it.

## Flags

None. Every requirement can be met as written. Two stage 1 checks were corrected in requirements.md because the A1
decision and the switch widths made them impossible as written: R4's "resize to 960" (Network and Performance use the
overlay there) and R6's "1280" (now side by side).
