# Details scrolling: design

Stage 2 of issue 7 (upstream issue 11). It meets [requirements.md](requirements.md) (R1 to R26). It starts from the state
of `issue-4-details-overlay` (PR 8): the shared `DetailsSplit` and the overlay in `tools/details_split.rs`. The code does
not exist yet; names below are proposals for the plan stage. Paths are under `crates/traceflare_app/src/` unless they say
otherwise. "Pinned source" means the crates in `Cargo.lock`: `gpui-pre` 0.3.12, `gpui-base`, `gpui-component` and
`gpui-kit` 0.10.0.

Each claim is marked **source** (a cited line in the pinned crates or in this repo at PR 8's head) or **inferred**.
Nothing was built or run for this stage. The inferred claims that carry the design are spikes in §9, to run first.

## Summary

- Each pane gets one scrolling `div` (`overflow_y_scroll` with a `ScrollHandle`). Every section is a plain child of it.
  No section scrolls (R1 to R3).
- Body, message and stack lines are drawn by `Lines`, a small custom element. Its height is `count * row::LOG`, and in
  `prepaint` it builds only the rows inside the clip, as `uniform_list` does for its items (R2, R23, R24).
- `DetailsScroll`, a second custom element, wraps the scrolling `div`. In its own `prepaint` it reads this frame's
  section layout, moves the offset to keep the anchor, lets the `div` prepaint, then picks and places the pinned
  heading. All of this happens in one frame (R7 to R10, R12 to R17).
- Both live in a new `tools/details_scroll.rs` with one state struct, `ScrollState`, that each pane's `DetailsState`
  owns. Network and Logs pass a list of sections; Memory and Performance do not change.
- Headings become focusable tab stops with the 2 px ring, Enter and Space go through GPUI's keyboard click, and Esc
  closes the pane and returns focus to the list (R19 to R22).
- No new tokens. `layout::FOCUS_RING` gets its first user.
- Two FLAGs (§10): R26 needs the Logs list (and the Network table, to test it) in a cached view of its own, and R7's
  test wording conflicts with R8.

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

The cost is f32 precision past 16.7 M px, that is, only bodies over 762,600 lines. All lines of one body shift together,
because each row is placed at `lines_top + 22 * i` from one rounded origin, so R2's "rows `row::LOG` apart" holds. The
sections after such a body may land up to 1 px off. The scroll range is also rounded to about 2.5 px, because
`round_to_two_decimals` multiplies by 100 before rounding (source: `div.rs:2495-2498`, `2527-2530`). Spike S2 checks
both; its fallback is in §9.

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
the first custom `Element` in the repo (source: no `impl Element for` under `crates/`). `DetailsSplit` does not change.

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
    /// One per heading, made on first use, kept for the pane's life.
    focus: HashMap<&'static str, FocusHandle>,
    /// Written by the elements during prepaint, read by the next prepaint and by the click handlers.
    frame: Rc<RefCell<Frame>>,
}

#[derive(Default)]
struct Frame {
    layout: Vec<(&'static str, LayoutId)>,               // this frame's sections, from `Probe`
    lines: Vec<(&'static str, LayoutId, usize)>,         // this frame's `Lines`
    geometry: Vec<SectionBox>,                           // content-space boxes at the last prepaint
    anchor: Anchor,                                      // §4
    pending: Option<Target>,                             // §4
    pinned: Option<(&'static str, Pixels)>,              // last pinned section and its y, for toggles
    focused: Option<&'static str>,                       // last focused heading, for R20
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
    /// Whether keyboard focus is on one of this pane's headings (R22).
    pub fn contains_focus(&self, window: &Window) -> bool;
    /// Scrolls `key`'s heading to the top edge on the next frame. Used by tests to reach a body (§7).
    pub fn reveal(&mut self, key: &'static str);
    /// A `Lines` element for section `key`.
    pub fn lines<V: 'static>(
        &self,
        id: impl Into<ElementId>,
        key: &'static str,
        count: usize,
        build: impl Fn(&mut V, Range<usize>, &mut Window, &mut Context<V>) -> Vec<AnyElement> + 'static,
        cx: &mut Context<V>,
    ) -> AnyElement;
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

/// The scroll area: the sections in one scrolling column, and the pinned heading over it.
pub(crate) fn details_scroll<V: 'static>(
    this: &mut V,
    state: fn(&mut V) -> &mut ScrollState, // like `RelatedState::sync`'s accessor (source: `network/details.rs:286-293`)
    sections: Vec<Section<V>>,
    cx: &mut Context<V>,
) -> AnyElement;
```

`details_scroll` builds, for each section, a `Probe` (a pass-through element that records its `LayoutId` in
`Frame::layout` during `request_layout`) around
`div#{section}-{key} { heading row, content when expanded }`. It puts them in
`div#{scroll}.overflow_y_scroll().track_scroll(&handle)`, and returns a `DetailsScroll` element that holds that `div`,
the shared `frame`, and a `cx.processor` closure that builds the pinned copy of section `i` on request. The pinned copy
uses the same heading builder with `Slot::Pinned`.

The heading row is one builder for both places:

```rust
enum Slot { InFlow, Pinned }
fn heading<V: 'static>(ids: ScrollIds, key, title, collapsed: bool, focused: bool, action: Option<&HeadingAction<V>>,
                       slot: Slot, state: fn(&mut V) -> &mut ScrollState, cx: &mut Context<V>) -> AnyElement;
```

It draws a chevron and the title, then the action button, with `px(S12) py(S8)`, so that a section's top is its heading's
top. Content follows with `px(S12) pb(S8)`. This replaces today's `py(S8)` section with `gap(S6)` (source:
`network/details.rs:834-855`). The space between heading and content grows by 2 px, and the pinned copy lines up exactly
with the heading it covers.

### What each pane passes in

- **Network** (`network/details.rs`): `section()` becomes a `Section` list in the same order (R4). The two body
  sections get a `HeadingAction` with today's Copy body ids, and their content ends in `state.lines("net-body-lines",
  "response-body", n, ...)` in place of the capped `uniform_list` (source: `network/details.rs:1045-1075`). `BODY_ROWS`
  and `DetailsState::scroll: [UniformListScrollHandle; 2]` go. `DetailsState::collapsed` moves into `ScrollState`.
- **Logs** (`logs/details.rs`): §5.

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
around its children (inferred; `layout_bounds` asserts it runs in prepaint, source: `window.rs:5525-5539`). So in one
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
    Reveal { key: &'static str },              // focus or test: heading at the edge, or its bottom at the bottom edge
}
```

**Each prepaint.** `DetailsScroll::request_layout` clears `Frame::layout` and `Frame::lines`, so they hold only this
frame's ids. Step (1) reads `window.layout_bounds(id)` for every `Probe` and `Lines` id recorded this frame.
`DetailsScroll` itself is not scrolled, so these are unscrolled positions, and subtracting the area's top gives content
space (inferred: the `div` pushes its offset only around its children, source: `div.rs:2437-2450`). Step (2) then picks
the offset:

- If `pending` is set, use it and clear it. `Top` gives 0. `Keep` gives `box(key).top - at`. `Reveal` moves the heading
  up to the edge, or down so that its bottom is at the area's bottom.
- Otherwise, if the boxes differ from last frame's `geometry`, resolve the anchor. `Start` stays 0 (R15 at offset 0).
  `Section` gives `top + min(px, height - 1)`. `Line` gives `lines_top + row::LOG * min(line, count - 1) + px`. If the
  anchored section is gone, use `Top`.
- Otherwise do nothing. A wheel frame leaves the offset to GPUI, so rounding never compounds into drift.

The offset is written with `handle.set_offset` (source: `div.rs:4461-4464`), and the `div` clamps it in the same prepaint
(source: `div.rs:2531-2540`). After step (3), the anchor is recomputed from the clamped offset and the new boxes are
stored.

How each case maps:

- **Toggling (R12, R13).** The click handler flips `collapsed` and sets `Keep { key, at }`. For an in-flow heading `at`
  is `top - edge` from the last frame. For the pinned copy it is the copy's last y (`Frame::pinned`). Collapsing from the
  pinned copy deep in a body puts that section's top at the edge, with the next section right under it. Expanding it
  again shows line 0 under the heading. Content above the toggled heading keeps its offset, so it does not move. The
  clamp applies when the range is too short.
- **Content arriving above the edge (R15).** Headers, timing, an Error section or Related filling in change the boxes,
  so the anchor is resolved and the section at the edge keeps its place. A resize that rewraps headers takes the same
  path.
- **Load full body (R16).** The new body is a new cache key (source: `BodyKey::bytes`, `network/details.rs:120-127`).
  Until its preview is ready, the pane keeps drawing the last ready preview of the same `(id, kind)`. A new
  `last_shown: HashMap<(EntryId, BodyKind), Arc<Rendered>>` holds it, outside the `retain(wanted)` sweep (source:
  `network/details.rs:776-779`), and clears it on a selection or session change. So the lines never collapse into a
  one-row skeleton while the preview renders. When the new preview arrives, a `Line` anchor keeps its index, clamped to
  the new count. A `Section` anchor keeps the heading where it was. A body that was `TooLarge` has no lines yet, so its
  anchor is a `Section` anchor and its heading stays.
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

## 6. Focus, keys and accessibility (R19 to R22)

- **Tab stops (R19).** Each in-flow heading row has `.track_focus(&state.focus[key]).tab_stop(true)`, as the Logs list
  does (source: `logs/view.rs:1293-1295`). It has no `tab_index`, so it sorts by insertion. Tab stops are inserted in
  paint order (source: `div.rs:2604-2614`). The list paints before the pane in both layouts, so Tab goes list, then
  headings top to bottom. Tab is bound by gpui-base's `Root`, which the app uses (source: `gpui-base root.rs:44`,
  `223`; `test_support.rs:53`).
- **Focus ring (R19).** The row always has a `layout::FOCUS_RING` border in transparent, and
  `.focus_visible(|s| s.border_color(accent))`. A mouse click shows no ring (source: `div.rs:1338-1348`; design
  language "Icons and focus"). The border is always there, so focus does not change the layout.
- **Enter and Space (R19).** A focused element with `on_click` gets a `ClickEvent::Keyboard` on Enter or Space key-up
  (source: `div.rs:3101-3135`). The heading's click handler is the toggle, so nothing else is needed. Space is bound to
  `ToggleExpand` and Enter to `OpenDetails` only in the list contexts, which do not contain the pane (source:
  `keymap.rs:121-137`).
- **Scrolling a focused heading into view (R20).** In step (2), `DetailsScroll` compares the focused heading (by
  `FocusHandle::is_focused`) with `Frame::focused`. On a change to a heading that is not fully visible, it applies
  `Target::Reveal`. Moving it to the edge also removes the pinned copy, because that heading is now the one at the edge.
  So the heading is never under the copy.
- **Labels and state (R21).** The toggle has `aria_label(title)` and `aria_expanded(!collapsed)` (source:
  `div.rs:1447`). The pinned toggle gets the same two, read by `ElementSnapshot::label()` and `expanded()` (source:
  `gpui-base test_support.rs:88`, `122`).
- **Esc (R22).** Escape is `ClearSelection` in `Shell && !Input` (source: `keymap.rs:19`, `79`). A heading is inside the
  shell and is not an input, so the shell handler runs and closes the pane (source: PR 8 `shell/mod.rs:1155-1161`,
  `625-636`). New: `close_logs_details` and `close_network_details` take `window`. When
  `details.scroll.contains_focus(window)` is true, they focus the list, as the Close buttons do (source:
  `network/details.rs:718-724`, `logs/details.rs:344-349`). Opening still moves no focus.
- **Overlay.** The pane sits in PR 8's `.occlude()` layer (source: `details_split.rs:139-146`). Its scrolling `div` and
  headings are children of that layer, so their hitboxes sit above the occluding one, and the wheel and clicks reach
  them (inferred). Tab order is the same as side by side.

## 7. Tests, the line counter and tokens (R23 to R26)

### Seams

- `details_scroll::LINES: Cell<usize>`, `#[cfg(test)]` thread-local, bumped by `Lines::prepaint` once per row built. It
  serves R23 and R24 for both panes, like `RENDER_JOBS` (source: `network/details.rs:33-38`).
- `ScrollState::reveal(key)` is the one way a test reaches a section that is not on screen.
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
- R19, R20, R22: Tab from the list, Enter, Space, Esc, and a Tab onto a heading below the view.
- R23 and R24: the 1,048,575-line response body and the 1 MiB Logs message, at `WINDOW_MIN` and 1800 x 1000, at the
  top, middle and end, and on toggle, wheel and handover frames: `0 < LINES <= 2 * ceil(h / row::LOG)`. A `try_find`
  over the first 400 line ids agrees.
- R25: `details_scroll_budget` (release, report-only unless `TRACEFLARE_BUDGETS=strict`).
- R26: §10, FLAG 1.

### Existing tests that change, and why

| Test (PR 8 head) | Change | Why |
| --- | --- | --- |
| Network `details_show_*` reading `net-body-line-*` (`network/view.rs:1556-1562`), `a_truncated_json_body_*`, `invalid_json_and_binary_bodies_*` (`1620-1680`), the image fallback test (`1885-1900`) | call `reveal("response-body")` before reading lines | Rows are built only on screen. Today's inner `uniform_list` built its first rows even when the body was below the pane's fold |
| Logs `details_show_full_text_and_metadata` (`logs/view.rs:2290-2330`), `a_ten_thousand_line_record_stays_virtualised_in_details` (`2332-2342`), the session tests reading `details-line-0` (`2598`, `2636`) | `reveal("message")` first where the message is below the fold at the test's size; the virtualised test's bound becomes R23's | the message now sits after Overview and Related in one scroll area |
| Logs `details_show_flutter_error_sections` (`2344-2370`) | none expected: heading ids and labels are kept | |
| Network `rendered_lines_are_cached_per_body` (`1594-1620`) | none | `RENDER_JOBS` and the cache are unchanged |
| `details_split.rs` per-tool tests | none expected | the pane's outer box does not change |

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
  a copy of `div.rs:3395-3446`. Kept as S2's fallback.
- **Wrapping or sideways-scrolling long lines**: R18 and Q5.
- **Keeping the inner lists with `occlude` to stop double scrolling**: R1 asks for no nested scroll at all.

## 9. Spikes to run first

Each is a throwaway GPUI test on PR 8's head plus the minimum code, reverted after.

| | Claim (inferred) | Run | If it fails |
| --- | --- | --- | --- |
| S1 | In a parent element's `prepaint`, `window.layout_bounds` of a descendant's `LayoutId` gives this frame's unscrolled bounds, and `ScrollHandle::set_offset` there is clamped and used by the child `div` in the same frame | three sections; grow section 0 between frames; section 1's screen top stays put in the frame that grows it | Move the anchor into our own scroll container (§8). The rest of the design holds |
| S2 | At 23 M px, f32 leaves no visible flaw: body rows stay 22 apart, Timing and Related rows do not overlap, the last row is reachable, 1 px wheel steps still move the view where the f32 step allows | 1,048,575-line body; scroll to the end with line and pixel deltas; read bounds; take a screenshot | If only sub-pixel wheel steps are lost: accept it and note it. If rows overlap: our own scroll container with f64 section offsets, each section laid out as its own root |
| S3 | Rows built in `Lines::prepaint` through `cx.processor` show in `try_find`, take clicks, and get the content mask of the scrolling `div` | 200-line body; `try_find` rows; check the built range against the mask | Build rows as `uniform_list` does with `view.update`, the same pattern |
| S4 | `FocusHandle::is_focused` in prepaint already reflects a Tab pressed this frame; Tab from the Network table and the Logs list reaches the first heading | requirements test 4 | If the table keeps Tab, give the pane a `tab_group` after the list; if focus lags a frame, apply `Reveal` from an `on_focus` listener |
| S5 | `.block_mouse_except_scroll()` on the pinned copy lets the wheel through and stops clicks and hover | wheel and click over the copy | `occlude()` plus a scroll listener on the copy that forwards the delta to the handle |
| S6 | A wheel over the pane re-renders the tool view and rebuilds the Logs list rows | read `Counter::LogsRows` across a pane wheel on the base | If it does not, FLAG 1 is void and the list stays as it is |

## 10. FLAGs

1. **R26 costs a list refactor.** A scroll wheel notifies the view that painted the scroll area (source:
   `div.rs:3442`), and notifying a view marks every ancestor view dirty (source: `window.rs:2479-2490`). So any pane
   scroll re-renders `LogsView` and `NetworkView`, and with them the list rows those views build inline. Making the pane a
   cached `Facet` does not help: its ancestors are still dirty. R26 is met only if the list itself is a cached view that
   is not an ancestor. Performance already draws its frames list this way (source: PR 8 `performance/view.rs:634-639`). Design:
   move the Logs list (`render_rows`, `LogsRows`) into a `Facet` drawn `.cached(..)`. For Network, wrap `DataTable` the
   same way and add a `NetworkRows` counter so the test can see it. This is a separable last step. If the user drops the
   list from R26, keep only the chrome assertions (TitleBar, Sidebar, Strip, the toolbars), which hold already. Today the
   inner lists have the same cost, so skipping it is no regression (inferred, S6).
2. **R7's test contradicts R8.** R7's test expects an element with the pinned heading's id at every offset. R8 says no
   second copy shows at offset 0. The design shows the copy only once the in-view heading has started to leave the edge
   (§3). The test checks "exactly one of the copy and the section's own heading is at the top edge".

## Open points for the plan

- The 2 px more space between a heading and its content (§2) is a visible change. Keeping today's exact spacing needs
  `pt(S8) pb(S6)` on the heading and `pb(S2)` on a collapsed section. Recommend accepting the 2 px.
- Copy body is reachable by mouse only, as today. R19 asks only for heading tab stops.
- `line_starts` still scans a Logs record once per selection on the UI thread (source: `logs/details.rs:257-259`). This
  is not on R24's list and is unchanged.
