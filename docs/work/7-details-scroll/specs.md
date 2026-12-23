# Details scrolling: design

Stage 2 of issue 7 (upstream issue 11). It meets [requirements.md](requirements.md) (R1 to R27). It starts from the state
of `issue-4-details-overlay` (PR 8): the shared `DetailsSplit` and the overlay in `tools/details_split.rs`. The code does
not exist yet; names below are proposals for the plan stage. Paths are under `crates/traceflare_app/src/` unless they say
otherwise. "Pinned source" means the crates in `Cargo.lock`: `gpui-pre` 0.3.12, `gpui-base`, `gpui-component` and
`gpui-kit` 0.10.0.

Each claim is marked **source** (a cited line in the pinned crates or in this repo at PR 8's head), **spike** (measured
by a throwaway test at stage 3, §9) or **inferred**. Line numbers in this repo refer to PR 8 at `95ed8f0`. Stage 3 ran
the six spikes in §9; all passed, so the design stands. It also corrected §2 and §6 for PR 8's newer focus code:
heading focus handles come from `DetailsSplit`, and Esc needs no new code.

## Summary

- Each pane gets one scrolling `div` (`overflow_y_scroll` with a `ScrollHandle`). Every section is a plain child of it.
  No section scrolls (R1 to R3).
- Body, message and stack lines are drawn by `Lines`, a small custom element. Its height is `count * row::LOG`, and in
  `prepaint` it builds only the rows inside the clip, as `uniform_list` does for its items (R2, R23, R24).
- `DetailsScroll`, a second custom element, wraps the scrolling `div`. In its own `prepaint` it reads this frame's
  section layout, moves the offset to keep the anchor, lets the `div` prepaint, then picks and places the pinned
  heading. All of this happens in one frame (R7 to R10, R12 to R17).
- Both live in a new `tools/details_scroll.rs` with one state struct, `ScrollState`, that each pane's `DetailsState`
  owns. Network and Logs pass a list of sections; Memory and Performance do not use it.
- Headings become focusable tab stops with the 2 px ring, and Enter and Space go through GPUI's keyboard click. Their
  focus handles live in `DetailsSplit` beside the header buttons' handles, so a heading keeps focus across a layout
  switch. Esc already closes the pane and returns focus to the list through PR 8's code (R19 to R22). A focused
  heading or header button that is no longer drawn hands the focus to the list.
- No new tokens. `layout::FOCUS_RING` gets its first user.
- The two FLAGs of stage 2 are settled (§10): R26 is narrowed to the shell chrome, and R7's test follows R8.

## 1. The scroll area (R1, R2, R3, R23, R24, R25)

### Candidates

The largest body is 1,048,575 lines at `row::LOG` = 22 px (source: `traceflare_ui/src/tokens.rs:193`), so
23,068,650 px of lines. An f32 holds every integer up to 2^24 = 16,777,216. Above that, up to 2^25, it holds only even
integers, so its step is 2 px (inferred: IEEE 754 single precision). That step starts at 762,600 lines.

| | GPUI `list` + `ListState` | `uniform_list` | gpui-base `v_virtual_list` | One scrolling `div` + windowed `Lines` |
| --- | --- | --- | --- | --- |
| Shape | items of any height, measured lazily | every item one height | heights given up front | sections laid out by Taffy; lines windowed |
| Largest body | one item per line: a `SumTree` of 1 M items built on select and on expand (inferred: `ListState::splice`, `list.rs:490-540`, inserts every item). One item per section: the body item is 23 M px tall and still needs windowing inside | cannot mix wrapping headers with fixed lines (source: it measures one item and uses its height for all, `uniform_list.rs:660-683`) | `Rc<Vec<Size<Pixels>>>` of 1 M sizes, re-summed on every change (source: `gpui-base virtual_list.rs:139-145`) | `Lines` asks Taffy for one fixed-height box. O(1) on select, toggle and wheel |
| f32 at 23 M px | positions come from `(item, offset_in_item)`, so per-line items draw exactly; the wheel still adds to an absolute `scroll_top` (source: `list.rs:886`) | n/a | absolute offset, same as `div` | absolute offset. Sections below the body sit on a 2 px grid; a wheel step under 1 px is lost there (§9 S2) |
| Content that changes height | must call `splice` or `remeasure_items` per change (source: `list.rs:1-4`, `list.rs:399-413`) | n/a | rebuild the sizes | Taffy lays out every section each frame; nothing to notify |
| Anchor | built in: `remeasure_items` keeps `(item, offset)` (source: `list.rs:404-413`) | n/a | none | `DetailsScroll` keeps `(section, line, px)` itself (§4) |
| Offscreen headings | not rendered, so not focusable and not tab stops (source: only `visible_range` items are built, `list.rs:856-911`) | n/a | same | every section is prepainted and painted, so every heading registers its tab stop (source: `div.rs:2604-2614`, no culling in `Style::paint`, `style.rs:688`) |

### Choice: one scrolling `div` plus windowed `Lines`

Reasons, in order:

1. It is the only candidate where select, collapse, expand and a wheel step cost the same for 1 line and for 1 M lines
   (R24). `list` with one item per line pays O(n) on expand. `v_virtual_list` pays O(n) on every change.
2. Offscreen headings stay in the tree, so Tab, focus and `aria_expanded` work on all of them (R19 to R21). In `list`
   a heading scrolled out of view loses its focus and its tab stop.
3. It keeps GPUI's own wheel handling, clamping and hit testing (source: `div.rs:3395-3446`, `div.rs:2488-2543`). The new
   code is the windowing and the anchor, not a scroll container.

The cost is f32 precision past 16.7 M px, that is, only past line 762,600 of a body. Spike S2 measured it with a
1,048,575-line body (§9): rows stay exactly 22 px apart, the section after the body starts exactly at the last row's
bottom, and the scroll range is exact (offset at the end 23,068,710 px, which is the content height minus the viewport).
The one loss is wheel resolution: past 16.7 M px of offset the offset moves in 2 px steps, so a 1 px wheel step moves
nothing and a 3 px step moves 4 (spike). Below that offset every step is exact. A slow trackpad drag in the last 286,000
lines of a 1 MiB, one-byte-per-line body therefore moves in coarse steps. This is accepted, as §9 S2 allowed for lost
sub-pixel steps; a user who needs that region uses a larger wheel step or the pinned heading.

### `Lines`

```rust
/// Rows of one fixed height, built only where the scroll area shows them.
pub(crate) struct Lines {
    id: ElementId,                // "net-body-lines", "logs-details-lines", ... (ids kept, §7)
    key: &'static str,            // the section the lines belong to, for the anchor
    count: usize,
    build: Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>, // from cx.processor
    frame: Rc<RefCell<Frame>>,    // shared with DetailsScroll, §2
}
```

- `request_layout`: one Taffy box, `w_full`, height `row::LOG * count`. It records `(key, layout_id, count)` in `frame`
  for the anchor.
- `prepaint(bounds)`: `clip = window.content_mask().bounds` (source: `window.rs:4560`). A child of the scrolling `div`
  is prepainted inside that `div`'s overflow mask (source: `div.rs:2437-2450`). The rows are
  `floor((clip.top - bounds.top) / row::LOG) .. ceil((clip.bottom - bounds.top) / row::LOG)`, clamped to `0..count`.
  There is no overscan, so at most `ceil(h / row::LOG) + 1` rows per body, within R23's `2 * ceil(h / row::LOG)`.
  Each row is laid out with `layout_as_root` and placed with `prepaint_at`. This is the same pattern as `uniform_list`
  (source: `uniform_list.rs:486-512`), including f64 for the row top.
- `paint`: paints the built rows.

Rows keep today's look: `mono_row()`, `.truncate()`, the 2,000 or 4,096 character cut, and the Logs search highlights
(R18).

## 2. The shared component (R1, R4 to R6, R10, R19 to R21)

### Where it lives

`tools/details_scroll.rs`, beside `tools/details_split.rs` and `tools/related.rs`, declared in `tools/mod.rs`. It is
the first custom `Element` in the repo (source: no `impl Element for` under `crates/`). `DetailsSplit` keeps the
headings' focus handles and takes the focus off whatever the pane stops drawing (§6).

### State

```rust
/// Ids of one pane's scroll area. Static, so a render allocates nothing.
#[derive(Clone, Copy)]
pub(crate) struct ScrollIds {
    pub scroll: &'static str,  // "net-details-scroll" | "logs-details-scroll"
    pub section: &'static str, // "net-section" | "logs-section"  -> "{section}-{key}"
    pub heading: &'static str, // "net-sec" | "details-section" -> "{heading}-{key}" (today's ids)
    pub pinned: &'static str,  // "net-pinned" | "logs-pinned"   -> "{pinned}", "{pinned}-toggle", "{pinned}-action"
}

/// One pane's scroll area: what is collapsed, where it is, and what it last drew.
pub(crate) struct ScrollState {
    ids: ScrollIds,
    handle: ScrollHandle,
    /// Kept across selections (R6). Network's moves here from `DetailsState::collapsed`.
    collapsed: HashSet<&'static str>,
    /// Written by the elements during prepaint, read by the next prepaint and by the click handlers.
    frame: Rc<RefCell<Frame>>,
}

#[derive(Default)]
struct Frame {
    sections: Vec<(&'static str, LayoutId)>,             // this frame's sections, from `Probe`
    headings: Vec<(&'static str, LayoutId)>,             // this frame's heading rows, from `Probe`
    lines: Vec<(&'static str, LayoutId, usize)>,         // this frame's `Lines`
    geometry: Vec<SectionBox>,                           // content-space boxes at the last prepaint
    pending: Option<Target>,                             // §4
    pinned: Option<(&'static str, Pixels, Pixels)>,      // last pinned section, its y and height
    focused: Option<&'static str>,                       // heading focused at the last prepaint, for R20
}

#[derive(Clone, Copy, PartialEq)]
struct SectionBox { key: &'static str, top: Pixels, height: Pixels, heading: Pixels, lines: Option<(Pixels, usize)> }
```

```rust
impl ScrollState {
    pub fn new(ids: ScrollIds) -> Self;
    pub fn is_collapsed(&self, key: &'static str) -> bool;
    /// Back to the top on the next frame (R14, R17).
    pub fn reset(&mut self);
    /// A `Lines` element for section `key`; `build` is what `cx.processor` gives.
    pub fn lines(
        &self,
        id: impl Into<ElementId>,
        key: &'static str,
        count: usize,
        build: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
    ) -> Lines;
}

/// One section as a pane describes it.
pub(crate) struct Section<V> {
    pub key: &'static str,
    pub title: &'static str,
    /// A button at the end of the heading, such as Copy body. Drawn in the pinned heading too (R10).
    pub action: Option<HeadingAction<V>>,
    /// Called only when the section is expanded.
    pub content: Box<dyn FnOnce(&mut V, &mut Context<V>) -> AnyElement>,
}

pub(crate) struct HeadingAction<V> {
    pub id: &'static str,    // "net-copy-body", "net-request-copy-body" (today's ids)
    pub label: &'static str, // "Copy body"
    pub run: Rc<dyn Fn(&mut V, &mut Context<V>)>,
}

// `Section::new(key, title, content)` makes a section without an action.

/// The scroll area: the sections in one scrolling column, and the pinned heading over it.
pub(crate) fn details_scroll<V: 'static>(
    this: &mut V,
    state: fn(&mut V) -> &mut ScrollState, // like `RelatedState::sync`'s accessor (source: `network/details.rs:286-293`)
    split: fn(&V) -> &DetailsSplit,                  // the headings' focus handles, `pane_focus(key)`
    sections: Vec<Section<V>>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement;
```

`details_scroll` builds, for each section, a `Probe` (a pass-through element that records its `LayoutId` in
`Frame::sections` during `request_layout`; the heading row has a `Probe` of its own, into `Frame::headings`) around
`div#{section}-{key} { heading row, content when expanded }`. It puts them in
`div#{scroll}.overflow_y_scroll().track_scroll(&handle)`, and returns a `DetailsScroll` element that holds that `div`,
the shared `frame`, and a `cx.processor` closure that builds the pinned copy of section `i` on request. The pinned copy
uses the same heading builder with `Slot::Pinned`.

The heading row is one builder for both places:

```rust
enum Slot { InFlow, Pinned }
fn heading<V: 'static>(state: fn(&mut V) -> &mut ScrollState, ids: ScrollIds, head: Head<V>, // key, title, focus, action
                       collapsed: bool, slot: Slot, window: &Window, cx: &mut Context<V>) -> Div;
```

It draws a chevron and the title, then the action button, with `px(S12) py(S8)`, so that a section's top is its heading's
top. Content follows with `px(S12) pb(S8)`. This replaces today's `py(S8)` section with `gap(S6)` (source:
`network/details.rs:834-855`). The space between heading and content grows by 2 px, and the pinned copy lines up exactly
with the heading it covers.

### What each pane passes in

- **Network** (`network/details.rs`): `section()` becomes a `Section` list in the same order (R4), and
  `details_scroll` gets `|this| &this.split`. The two body
  sections get a `HeadingAction` with today's Copy body ids, and their content ends in `state.lines("net-body-lines",
  "response-body", n, ...)` in place of the capped `uniform_list` (source: `network/details.rs:1045-1075`). `BODY_ROWS`
  and `DetailsState::scroll: [UniformListScrollHandle; 2]` go. `DetailsState::collapsed` moves into `ScrollState`.
- **Logs** (`logs/details.rs`): §5, with `|this| &this.split` as in Network. A pane passes no focus handles.

## 3. The pinned heading (R7 to R11, R20)

`DetailsScroll` is a custom element with two children: the scrolling `div`, then the pinned slot.

**Which section is in view.** After the `div` prepaints, `edge = -handle.offset().y` in content space. The section in
view is the last `SectionBox` with `top <= edge`; past the last one it is the last section (R7, Q1).

**When it shows.** Only when `top < edge`, that is, the section's own heading has started to leave the top edge. At
offset 0, and when everything fits, `edge = 0 = top` of the first section, so no pinned copy is built (R8). When a
heading's top is exactly at the edge, that heading is the one at the edge.

**Push.** The processor builds the copy for section `k`. `DetailsScroll` lays it out with `layout_as_root` at the area's
width to get its height `h`. Its y is `min(0, next.top - edge - h)`, where `next` is section `k + 1` (R9). The copy's
bottom is therefore never below the next heading's top. When the next heading's top reaches the edge, it becomes section
`k` of the next frame's choice. There is no animation.

**Same frame, no flicker.** GPUI computes the whole tree's layout before any prepaint, and a parent prepaints before and
around its children (spike S1: a parent element read its descendants' `layout_bounds`, set the offset, and the child
`div` used it in the same frame; `layout_bounds` asserts it runs in prepaint, source: `window.rs:5525-5539`). So in one
`DetailsScroll::prepaint` the order is: (1) read the section boxes, (2) set the anchored offset (§4), (3) prepaint the
`div`, which clamps, (4) read the clamped offset, choose `k`, build, lay out and place the copy. A wheel event, a toggle
and a resize all see the heading for the offset that frame paints.

**Clicks, Copy body and hover.** The copy is painted after the `div`, so its hitbox is on top. Its root uses
`.block_mouse_except_scroll()`: content under it gets no hover or click, and the wheel still reaches the scroll area
(source: `window.rs:919-931`, `div.rs:1313`). Its toggle (`{pinned}-toggle`) and action (`{pinned}-action`) carry the
section's own listeners, so they toggle and copy that section (R10). The copy is placed under
`with_content_mask(area bounds)`, so a pushed copy never draws over the fixed header above (R11). It has the surface
background and the section border, so it hides the heading it covers.

**Focus.** The copy has no `track_focus` and no tab stop (R20). When its section's own heading has keyboard focus, the
copy draws the same focus ring. The processor gets `window` and reads `is_focused`.

## 4. Scroll anchoring (R12 to R17)

`Frame::anchor` says what is at the top edge:

```rust
enum Anchor {
    Start,                                                     // offset 0
    Section { key: &'static str, px: Pixels },                 // px from the section's top to the edge
    Line { key: &'static str, line: usize, px: Pixels },       // edge inside a `Lines`
}
enum Target {
    Top,                                       // reset(): selection or session changed
    Keep { key: &'static str, at: Pixels },    // toggle: heading `key` stays `at` px below the edge
}
```

**Each prepaint.** `DetailsScroll::request_layout` clears `Frame::sections`, `Frame::headings` and
`Frame::lines`, so they hold only this
frame's ids. Step (1) reads `window.layout_bounds(id)` for every `Probe` and `Lines` id recorded this frame.
`DetailsScroll` itself is not scrolled, so these are unscrolled positions, and subtracting the area's top gives content
space (spike S1; the `div` pushes its offset only around its children, source: `div.rs:2437-2450`). Step (2) then picks
the offset:

- If `pending` is set, use it and clear it. `Top` gives 0. `Keep` gives `box(key).top - at`.
- Otherwise, if the boxes differ from last frame's `geometry`, take the anchor of the current offset in last frame's
  boxes and resolve it in the new ones. A wheel step in the same frame is kept that way. The anchor is a `Line` when the
  edge is inside a `Lines`. Otherwise, when the next section's heading starts no more than the pinned copy's height
  below the edge and that section is still there, it is a `Section` on that next section, with a negative `px`: what the user sees
  under the edge is that heading, not the end of the section above it. Otherwise it is a `Section` on the section in
  view. `Start` stays 0 (R15 at offset 0). `Section` gives `top + min(px, height)`. `Line` gives
  `lines_top + row::LOG * min(line, count - 1) + px`, or the section's top when its rows are gone. If the anchored
  section is gone, use `Top`.
- Otherwise do nothing. A wheel frame leaves the offset to GPUI, so rounding never compounds into drift.

The offset is written with `handle.set_offset` (source: `div.rs:4461-4464`), and the `div` clamps it in the same prepaint
(source: `div.rs:2531-2540`). After step (3), the new boxes and the pinned copy's place and height are stored.

How each case maps:

- **Toggling (R12, R13).** The click handler flips `collapsed` and sets `Keep { key, at }`. While the pinned copy shows the
  section, `at` is the copy's last y (`Frame::pinned`), also for Enter on the focused heading under it; else it is
  `top - edge` from the last frame. Collapsing from the
  pinned copy deep in a body puts that section's top at the edge, with the next section right under it. Expanding it
  again shows line 0 under the heading. Content above the toggled heading keeps its offset, so it does not move. The
  clamp applies when the range is too short.
- **Content arriving above the edge (R15).** Headers, timing, an Error section or Related filling in change the boxes,
  so the anchor is resolved and the section at the edge keeps its place. A resize that rewraps headers takes the same
  path. Inside a long headers section, the first visible header row is not kept when the divider narrows the pane and
  the rows rewrap: the section keeps its distance to the edge instead, which was accepted in review.
- **Load full body (R16).** The new body is a new cache key (source: `BodyKey::bytes`, `network/details.rs:120-127`).
  Until its preview is ready, the body's section keeps drawing what it drew last, whole: the `TooLarge` message, or the
  "Showing the first" notice, the button and the old lines. A `last_shown: HashMap<(EntryId, BodyKind), Shown>` holds
  that state and its preview, outside the `retain(wanted)` sweep (source: `network/details.rs:776-779`), and clears it on
  a selection or session change, and each entry whose body is no longer captured or too large. So the section never shrinks to a skeleton or loses its notice before the new lines
  land, the offset is never clamped on the way, and the notice and button never disagree with the lines on screen. The
  kept button shows the spinner and takes no click, so it starts no second load. A body that is gone or failed
  (`Evicted`, `Unavailable`, `NotCaptured`) shows that at once, never the earlier content. When the new preview
  arrives, a `Line` anchor keeps its index, clamped to the new count, and a `Section` anchor keeps the heading where it
  was. The same state also covers expanding a collapsed body, whose cached preview was dropped.
- **A new selection (R14).** Network calls `reset()` where it already sees `shown != Some(rec.id)` (source:
  `network/details.rs:613-619`). Logs calls it where it rebuilds the line index for a new `(session, id)` (source:
  `logs/details.rs:257-262`). The collapsed set stays (R6).
- **A new session (R17).** `details_session_changed` already clears `shown` (source: `network/details.rs:436-449`), so the
  next render resets. Logs keys its index by session, so it resets too.

## 5. Logs (R5, R11, R18)

The shell keeps its fixed header, the "Details" row with Copy, Copy as JSON and Close (source: `logs/details.rs:329-351`),
now with `p(S12)` and a bottom border like Network's. Everything else moves into `details_scroll`:

| Key | Title | Content | Today (source: `logs/details.rs`) |
| --- | --- | --- | --- |
| `overview` | Overview | Time, Level, Source, Logger, Run, "Before TraceFlare connected" | fixed column, 352-381 |
| `related` | Related | frame and requests; empty until computed | block with its own "Related" label, 139-188, 382 |
| `summary` | Summary | wrapping summary | heading and text, 386-393 |
| `widget` | Caused by widget | widget and location, only with either | 394-419 |
| `stack` | Stack trace | `Lines` `logs-details-stack`, every frame | `uniform_list` capped at 10 rows, 420-436 |
| `message` | Message | `Lines` `logs-details-lines`, every line | `uniform_list` filling the rest, 439-452 |

- The Flutter error sections show only for a record with an error, as today.
- The heading ids stay `details-section-{key}`, so the existing `details-section-summary`, `-widget`, `-stack` and
  `-message` ids keep their meaning, and `overview` and `related` are added. The Related block's own
  `logs-related-heading` label goes, since the section heading replaces it.
- `DetailsState::message_scroll` and `stack_scroll` go. `scroll: ScrollState` and its collapsed set come in. The set is
  separate from Network's (R6).
- `render_detail_lines` and `render_stack_rows` keep their bodies and become the `build` closures of the two `Lines`.
- Consequence (Q4): the metadata now scrolls away, and the message no longer fills the pane's bottom.

## 6. Focus, keys and accessibility (R19 to R22, R27)

PR 8 changed the pane's focus code after stage 2: header buttons keep their focus handles in `DetailsSplit`
(`header_buttons`, source: PR 8 `details_split.rs:80`, `96-100`), the overlay binds Tab and Shift+Tab in the covered
body and traps focus inside the overlay (`details_split.rs:23-32`, `185-205`, `215-240`), and `DetailsSplit::render`
takes the list's focus handle and moves focus there when the pane closes with focus inside it (`110-145`). The design
below builds on that code. Spike S4 measured every claim here on PR 8's head with focusable Network headings.

- **Focus handles.** `DetailsSplit` keeps one map of handles that the pane draws in both layouts. Its `header_buttons`
  map becomes `pane_handles`, and a new `pane_focus(id, cx) -> FocusHandle` returns the stored handle, made on first use.
  `header_button(id, cx)` builds on it. `details_scroll` asks it for each section's handle, and the in-flow heading
  toggle tracks that handle as a tab stop. Because the
  check that keeps focus across a layout switch (`keeps_control_focus`, `details_split.rs`) reads that map, a
  focused heading keeps focus when the window crosses the switch width, in both directions (spike S4). `ScrollState`
  holds no handles.
- **Tab order beside the list (R19).** Tab stops are inserted in paint order (source: `div.rs:2604-2614`). From the
  list, Tab goes to Copy URL, Copy headers, Close, then each heading from top to bottom, then out of the pane (spike S4,
  Network at 1280: `net-copy-url`, `net-copy-headers`, `net-details-close`, `net-sec-overview` ... `net-sec-related`,
  then focus leaves the pane). Logs is the same with Copy, Copy as JSON, Close, then its headings.
- **Tab order in the overlay (R19).** The headings are inside the overlay's `tab_group`, so the trap cycles through the
  header buttons and then the headings and back to the first button (spike S4, Network at 960). Issue 13 lands first:
  it takes everything the overlay covers out of the Tab order and may remove `overlay_tab_bindings` and `overlay_end`.
  This design does not use them. What it needs from the overlay is only that the headings are tab stops inside the
  pane, after the header buttons, so the pane's **last** tab stop is now its last heading, not Close. On PR 8, Shift+Tab
  from the covered list landed on `net-sec-related` (spike S4); after issue 13 the same holds for any test that walks
  backwards into the pane. Any test issue 13 leaves that names Close as the pane's last stop changes (§7).
- **Focus ring (R19).** The row always has a transparent `layout::FOCUS_RING` border, taken out of its padding, and
  colours it with the accent when its heading is focused and the last input was a key, which is GPUI's `focus_visible`
  test. It is made by hand because the toggle holds the focus, not the row, and the pinned copy draws the same ring
  without the focus.
- **Enter and Space (R19).** A focused element with `on_click` gets a `ClickEvent::Keyboard` on Enter or Space key-up
  (source: `div.rs:3101-3135`). The heading's click handler is the toggle, so nothing else is needed (spike S4: Enter on
  a focused Overview heading collapsed it, Space expanded it again). Space is bound to `ToggleExpand` and Enter to
  `OpenDetails` only in the list contexts, which do not contain the pane (source: `keymap.rs:121-137`).
- **Scrolling a focused heading into view (R20).** `DetailsScroll` compares the focused heading (by
  `FocusHandle::is_focused`) with `Frame::focused`. On a change, with no `pending` target, it moves the anchored offset
  so the whole heading row shows: up to the edge, or down until its bottom is at the area's bottom. Moving it to the
  edge also removes the pinned copy, because that heading is now the one at the edge. So the heading is never under the
  copy. `is_focused` already reflects a Tab in the first frame drawn after it (spike S4: a probe in prepaint saw the new
  heading on every one of 14 presses in each layout), so no `on_focus` listener is needed.
- **Focus on what is no longer drawn.** A heading or a header button can go with its record while it has the focus:
  the Error section on another request, all of them when the selection clears beside the list. The palette can also
  hand the focus back to one that went while it was open. Keys sent to what is not drawn reach no handler. So when
  `DetailsSplit::render` sees one of `pane_handles` focused, it defers a check until the frame is drawn: if the pane's
  container does not contain that handle and it still has the focus, the list takes it, so the arrow keys, j and k work
  at once. The check reads the drawn frame because Performance builds its pane in a cached view, after `render`. It is
  in `DetailsSplit`, so Logs and Performance get it too.
- **Labels and state (R21).** The toggle has `aria_label(title)` and `aria_expanded(!collapsed)` (source:
  `div.rs:1447`). The pinned toggle gets the same two, read by `ElementSnapshot::label()` and `expanded()` (source:
  `gpui-base test_support.rs:88`, `122`).
- **Esc (R22).** No new code. Escape is `ClearSelection` in `Shell && !Input` (source: `keymap.rs:19`, `79`); a heading
  is inside the shell and is not an input, so the shell closes the pane (source: PR 8 `shell/mod.rs:1155-1161`,
  `625-636`). The heading is inside the pane's focus container, so `DetailsSplit::render` sees the pane close with focus
  inside it and focuses the list (source: `details_split.rs:119-145`). Spike S4: Esc with `net-sec-request-headers`
  focused closed the pane and focused the list, beside the list and in the overlay. Opening still moves no focus.
- **Clicks keep the list's focus (R27).** GPUI focuses an element with a tracked focus handle on mouse down, unless a
  deeper listener on the same event has called `window.prevent_default()`; mouse listeners run in the bubble phase from
  the deepest element out (source: `div.rs:2825-2840`; `window.rs:6236-6240` iterates listeners in reverse paint
  order). Today the pane's container tracks the pane's focus handle (`details_split.rs:187`, and the overlay container),
  so any click in the pane focuses it, and each heading tracks its own handle. Two listeners, each
  `.on_any_mouse_down(|_, window, _| window.prevent_default())`:
  - on the pane root (`net-details`, `logs-details`), which covers the fixed header's text, the section content and the
    lines. The pinned copy blocks the mouse behind it, so a click there reaches no focus listener at all;
  - on each in-flow heading toggle in `details_scroll.rs`, because the toggle's own focus listener runs before any
    listener of an element around it, and after the toggle's own.

  The click handler still runs, so the section still toggles, and the heading stays a tab stop for Tab, Enter and Space.
  Header buttons are `gpui-component` `Button`s whose own listeners run first, so they still take focus on click, as on
  PR 8. Neither listener is in `DetailsSplit`, so Performance's pane takes clicks as before. Spike at stage 3 on PR 8's head, Network
  with focusable headings, at 1280 and 960: without the listeners, a click on `net-details-url` or on
  `net-sec-overview` left the list unfocused and Down did nothing. With them, the list kept focus and Down moved the
  selection (3 to 4, then 4 to 5), the Overview section still toggled on its click, and Tab from the list still reached
  `net-sec-overview` and Enter toggled it.
- **Overlay wheel and clicks.** The pane sits in PR 8's `.occlude()` layer (source: `details_split.rs:223`). Its
  scrolling `div` and headings are children of that layer, so their hitboxes sit above the occluding one: the failing
  test in plan.md scrolls the pane in the overlay at 960 (spike).

## 7. Tests, the line counter and tokens (R23 to R26)

### Seams

- `details_scroll::LINES: Cell<usize>`, `#[cfg(test)]` thread-local, bumped by `Lines::prepaint` once per row built. It
  serves R23 and R24 for both panes, like `RENDER_JOBS` (source: `network/details.rs:33-38`).
- A test reaches a section that is not on screen with the `wheel` test helper.
- `test_support::wheel(cx, over: &str, dy: Pixels)` sends a `ScrollEvent` at the centre of element `over`. It wraps the
  `ScrollEvent` pattern that `details_split.rs` tests already import.
- Ids: `{pinned}`, `{pinned}-toggle` and `{pinned}-action` (new). Section, heading, line and copy ids keep today's names.
  `net-details-scroll` gets `.test_support()`, and `logs-details-scroll` is new.

### New tests

One per requirement, run in both layouts where it says so. Each uses element bounds, labels and counters, never
`ScrollState` internals.

- R1 and R2: wheel over line 50 of a 200-line body; the line and `net-sec-response-body` move by the same delta, and
  lines `i` and `i + 1` are `row::LOG` apart. The same in Logs over `details-stack-*` and `details-line-*`.
- R7 to R9: at a series of offsets, exactly one of {`{pinned}`, the in-view section's own heading} has its top at the
  top edge, and the copy's bottom is at or above the next heading's top.
- R10, R11, R21: click `{pinned}-toggle` and `{pinned}-action`; the copy's top is never above the area's top; its label
  and `expanded()` match the section's.
- R12 to R17: one test each, as the requirement words it. R16 uses a reloaded body and checks every frame until the new
  preview lands.
- R19, R20, R22: Tab from the list, Enter, Space, Esc, a Tab onto a heading below the view, and a heading that keeps
  focus across a layout switch, in both layouts.
- R23 and R24: the 1,048,575-line response body and the 1 MiB Logs message, at `WINDOW_MIN` and 1800 x 1000, at the
  top, middle and end, and on toggle, wheel and handover frames: `0 < LINES <= 2 * ceil(h / row::LOG)`. A `try_find`
  over the first 400 line ids agrees.
- R25: `details_scroll_budget` (release, report-only unless `TRACEFLARE_BUDGETS=strict`).
- R26: six wheel steps over the pane rebuild none of `TitleBar`, `Sidebar`, `Strip` and the tool's toolbar counter.

### Existing tests that change, and why

| Test (PR 8 head) | Change | Why |
| --- | --- | --- |
| Network `details_show_*` reading `net-body-line-*` (`network/view.rs:1556-1562`), `a_truncated_json_body_*`, `invalid_json_and_binary_bodies_*` (`1620-1680`), the image fallback test (`1885-1900`) | scroll to the response body with `wheel` before reading lines | Rows are built only on screen. Today's inner `uniform_list` built its first rows even when the body was below the pane's fold |
| Logs `details_show_full_text_and_metadata` (`logs/view.rs:2290-2330`), `a_ten_thousand_line_record_stays_virtualised_in_details` (`2332-2342`), the session tests reading `details-line-0` (`2598`, `2636`) | scroll to the message with `wheel` first where it is below the fold at the test's size; the virtualised test's bound becomes R23's | the message now sits after Overview and Related in one scroll area |
| Logs `details_show_flutter_error_sections` (`2344-2370`) | none expected: heading ids and labels are kept | |
| Network `rendered_lines_are_cached_per_body` (`1594-1620`) | none | `RENDER_JOBS` and the cache are unchanged |
| `details_split.rs` tests as issue 13 leaves them that name Close as the pane's last tab stop (on PR 8: `covered_stops_enter_the_overlay_at_the_correct_end`, Shift+Tab) | expect `Case::last_stop()`: the last heading for Network (`net-sec-related`) and Logs (`details-section-message`), Close for Performance | the headings are tab stops after Close (§6) |
| `details_split.rs` `tab_leaves_the_side_by_side_pane_after_an_overlay` (PR 8 `958-969`), if issue 13 keeps it | tab to `last_stop()`, then check that one more Tab leaves the pane's container | after Close, Tab now lands on a heading, so the old "no header control focused" check passes without testing that focus leaves |
| `details_split.rs` other per-tool tests (`tab_to(.., 12, ..)`, Esc, resize with Close focused) | none | header buttons still come first in tab order; 12 presses still reach Close |

### Tokens

None new. Rows use `row::LOG`, `font::DENSE`, `font::LINE_HEIGHT_LOG`. Headings use `font::LABEL`, `space::S8`,
`space::S12`. The ring uses `layout::FOCUS_RING` and the accent colour (source: `tokens.rs:158`, `193`, `243`).

## 8. Rejected alternatives

- **GPUI `list`, one item per line**: O(n) `splice` on expand (R24), and offscreen headings drop out of focus (R19).
- **GPUI `list`, one item per section**: the body item still needs `Lines` inside, and the wheel still uses an absolute
  f32 `scroll_top`. It adds `remeasure` bookkeeping for every height change and loses offscreen focus.
- **`uniform_list` for the whole area**: one height for every item; headers and errors wrap.
- **gpui-base `v_virtual_list`**: needs every row's size up front, 1 M entries, rebuilt on each change.
- **Pinned heading chosen in `render` from last frame's boxes**: right for wheel frames, one frame late on toggle,
  arrival and resize (flicker, R7).
- **A `Lines` that windows from last frame's offset in `render`**: one frame of blank rows on fast scrolls.
- **Our own scroll container (custom wheel, clamp and hitbox)**: exact f64 section positions, but about twice the code and
  a copy of `div.rs:3395-3446`. It was S2's fallback; S2 passed.
- **Wrapping or sideways-scrolling long lines**: R18 and Q5.
- **Keeping the inner lists with `occlude` to stop double scrolling**: R1 asks for no nested scroll at all.

## 9. Spikes

Each was a throwaway test on PR 8's head (`95ed8f0`) plus the minimum code, run in the debug test profile and then
deleted. All six passed, so no fallback applies.

| | Claim | What ran | Result |
| --- | --- | --- | --- |
| S1 | In a parent element's `prepaint`, `window.layout_bounds` of a descendant's `LayoutId` gives this frame's unscrolled bounds, and `ScrollHandle::set_offset` there is clamped and used by the child `div` in the same frame | A custom parent around a scrolling `div` (400 px) with three 300 px sections, each wrapped in a `Probe`. Offset -350, so the edge is 50 px into section 1. Section 0 grows by 200 px, then one frame is drawn | **Pass.** Without the anchor, section 1's top moves from -50 to 150 in that frame. With it, it stays at -50 and the offset is -550. An offset of -100,000 set in the parent's prepaint comes out as -700, the maximum, in the same frame, with one prepaint per frame |
| S2 | At 23 M px, f32 leaves no visible flaw | A 1,048,575-line `Lines` (23,068,650 px) between a 300 px and a 130 px section, scrolled to the end, to 11,534,000 and to 18,000,000, with wheel steps of 1, 1, 1, -1, -1, 0.5 and 3 px | **Pass, with a noted loss.** At the end: offset 23,068,710 = maximum = content minus viewport; the last row is fully visible with its bottom at 270, where the next section starts; rows 22.00 px apart across the window; 13 rows built. Wheel at 11.5 M px: every step exact. At 18 M px and at the end: 1 px and 0.5 px steps move 0, 3 px moves 4. Accepted (§1) |
| S3 | Rows built in `Lines::prepaint` through `cx.processor` show in `try_find`, take clicks, and are limited to the scrolling `div`'s content mask | The same harness at offset 0 with 70 px of the body on screen | **Pass.** 4 rows built (rows 0 to 3, the ones that touch the 70 px), all found by `try_find`; a click on row 1 reached its `on_click` |
| S4 | `FocusHandle::is_focused` in prepaint reflects a Tab in the same frame; Tab from the list reaches the first heading | Network headings made focusable with handles from `DetailsSplit`, at 1280 and 960; 14 Tabs from the list; Shift+Tab from the list; a layout switch and Esc with a heading focused; Enter and Space on a heading | **Pass.** Orders as in §6. A prepaint probe saw the newly focused heading on every press. A focused heading kept focus across 1280 to 960 and back. Esc closed the pane and focused the list in both layouts. Enter collapsed the heading's section and Space expanded it |
| S5 | `.block_mouse_except_scroll()` on the pinned copy lets the wheel through and stops clicks | A 30 px copy with that style over the scrolling `div`, a clickable row under it | **Pass.** A -50 px wheel over the copy scrolled the area by -50. A click on the copy reached only the copy's handler, not the row under it |
| S6 | A wheel over the pane re-renders the tool view and rebuilds the Logs list rows | Six -30 px wheels over each pane at 1280, render counters before and after | **Pass (claim confirmed).** Network: `main_window` 12, `network_view` 12. Logs: `main_window` 12, `logs_view` 12, `logs_rows` 384. Title bar, sidebar, strip, toolbars and the details pane counters: 0. This is today's behaviour, and the narrowed R26 holds already |

The bug itself, measured the same way, is in [plan.md](plan.md), "The failing test".

## 10. FLAGs from stage 2, settled

1. **R26 and the list.** A scroll wheel notifies the view that painted the scroll area (source: `div.rs:3442`), and
   notifying a view marks every ancestor view dirty (source: `window.rs:2479-2490`), so a pane scroll re-renders
   `LogsView` and `NetworkView` and the rows they build inline (spike S6). The user narrowed R26 to the shell chrome,
   which holds already. If the R25 budget test misses its limits, moving the Logs list (and the Network table) into a
   cached view of its own comes back as a task; Performance's frames list shows the pattern (source: PR 8
   `performance/view.rs:634-639`).
2. **R7's test and R8.** R7's test now reads "exactly one heading, the pinned copy or the section's own, is at the top
   edge", which matches the design (§3).

## Open points

- The 2 px more space between a heading and its content (§2) is accepted by the user.
- Copy body is reachable by mouse only, as today. R19 asks only for heading tab stops.
- `line_starts` still scans a Logs record once per selection on the UI thread (source: `logs/details.rs:257-259`). This
  is not on R24's list and is unchanged.
