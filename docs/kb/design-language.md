# Design language and UI layout

Read this before any UI change. Values live in code; this page says where, and which rules apply.
Each rule names its source. "Unknown" means the repo gives no answer.

## Tokens are the only source of visual values

- Colours, sizes, radii, durations and column widths are defined in
  [`crates/traceflare_ui/src/tokens.rs`](../../crates/traceflare_ui/src/tokens.rs) and nowhere else
  (its module doc). Views never hard-code them ([design §10.4](../design/2026-11-18-traceflare-design.md)).
- Views read the active palette with `cx.tokens()` (`TokensExt` in
  [`theme.rs`](../../crates/traceflare_ui/src/theme.rs)). Sizes come from the `tokens` modules:
  `font`, `space`, `radius`, `row`, `motion`, `layout`, `table`, `alpha`.
- A new token gets a pinning assertion in the `tests` module of `tokens.rs`, as the existing ones do.
- Is the "views never hard-code values" rule checked automatically? Unknown. The design says the
  builder would add a check ([§10.4](../design/2026-11-18-traceflare-design.md)); none was found in
  the code.

## Look

| Topic | Rule | Source |
| --- | --- | --- |
| Palette | 13 semantic colours plus `scrim`, for dark and light. Do not copy hex values into docs or code; read `DARK` and `LIGHT`. | `tokens.rs` |
| Contrast | `text`, `text_muted`, `accent`, status and lane colours at least 4.5:1 on `bg`, `surface` and `elevated`. `text_faint` at least 3:1, for disabled and decorative text only. | `tokens.rs` tests, design §10.4 |
| Colour is never the only signal | Status also carries text, an icon or a size change. | design §10.4 |
| Fonts | Inter for UI, JetBrains Mono for code, paths, logs and numbers. Bundled, so metrics match on every OS. Tables use tabular figures (`font::tabular_figures`). | `tokens.rs`, design §10.4, §14.1 |
| Type scale | 11 label, 12 dense body (the default), 13 body, 14 section, 16 page, 20 empty-state heading. Weights 400, 500, 600. Line height 1.4 UI, 1.5 logs. | `tokens.rs` `font` |
| Spacing | 4-point grid: 2, 4, 6, 8, 12, 16, 20, 24, 32 (`space::S*`). | `tokens.rs` `space` |
| Radii | 4 chip, 6 control, 8 panel, 12 dialog. | `tokens.rs` `radius` |
| Row heights | 26 tables and trees, 22 log lines. Fixed per view so virtualization stays O(1). | `tokens.rs` `row`, design §9.3 |
| Separation | Borders, not shadows. Only popovers and the palette get one soft shadow. | design §10.4 |
| Motion | 100 ms hover and press, 160 ms panel, 200 ms overlay, ease-out. Reduced motion means instant (`motion::duration`). Never animate data redraws or anything while the user scrubs, pans or zooms. | `tokens.rs` `motion`, design §10.4 |
| Icons and focus | Lucide at 14 and 16 px. Keyboard focus shows a 2 px accent ring; mouse focus shows none. | design §10.4, `layout::FOCUS_RING` |
| Text | Short and plain: say what happened and what to do next. | CONTRIBUTING.md |

## Window and layout

- Default window 1280x800, minimum 960x600: `layout::WINDOW_DEFAULT`, `layout::WINDOW_MIN`, applied in
  [`app.rs`](../../crates/traceflare_app/src/app.rs) (`main_window_options`). Every view must work at
  `WINDOW_MIN`.
- Shell: title bar, a fixed 208 px sidebar (`layout::SIDEBAR_WIDTH`), a session strip above every tool
  (`layout::STRIP_HEIGHT`), then the tool body (design §8.2). A tool body is a virtualized list or
  chart plus a details pane on the right with a **Related** section of cross-links.
- Tables and logs are virtualized: only visible rows are built. Column widths are fixed in `tokens::table`.
- **Details pane.** Tokens `layout::DETAILS_WIDTH` (default), `DETAILS_MIN` and `DETAILS_MAX`.
  - Network, Logs and Performance put the list and the pane in a user-resizable horizontal split:
    `h_resizable` with `resizable_panel().size(width).size_range(DETAILS_MIN..DETAILS_MAX).flex_none()`
    from `gpui_kit::component::resizable`. The chosen width is kept in view state from
    `ResizablePanelEvent` (`sizes().last()`). See `with_details` in
    [`logs/view.rs`](../../crates/traceflare_app/src/tools/logs/view.rs), `with_details` in
    [`network/details.rs`](../../crates/traceflare_app/src/tools/network/details.rs) (id `net-split`) and
    `with_details` in [`performance/details.rs`](../../crates/traceflare_app/src/tools/performance/details.rs)
    (id `perf-split`).
  - The Memory tabs use a fixed `.w(layout::DETAILS_WIDTH)` pane that does not resize
    (`leaks_tab.rs`, `classes_tab.rs`, `snapshot_tab.rs` in `tools/memory/`).
  - What the pane does when the window is narrower than list plus `DETAILS_MIN`, and how the split
    behaves when dragged past its limits: unknown. The repo has no rule. Issue 1 (GitHub issue 1 of the
    fork) reports both as bugs.
- Dismissal: Esc closes the details, then clears the selection, then the range
  (test `escape_closes_details_then_clears_selection_then_range` in `tools/network/view.rs`).

## States every view designs (design §10.5)

- **Loading:** a skeleton only after 150 ms (`motion::LOADING_DELAY`); long work shows progress and can be cancelled.
- **Empty:** says what will appear and the one action that gets it, with its shortcut.
- **Error:** plain language, what to do next, raw details collapsible and copyable.
- **Disconnected:** data stays, a banner shows reconnection, export still works.
- **Mode mismatch:** debug and profile banners (design §8.1).

## Also required

- Both themes finished, every action keyboard-reachable and listed in the palette, and a screenshot or
  short recording for UI pull requests (design §13 definition of done, CONTRIBUTING.md).
- Native feel per OS (design §10.6) and accessibility rules (design §10.7). Screen-reader support: the
  design records it as a known limitation; the current state is unknown.
- Performance budgets for scroll, pan, zoom and resize are in [design §10.2](../design/2026-11-18-traceflare-design.md).
