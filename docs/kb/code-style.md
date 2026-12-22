# Code style and conventions

Only rules the repo states are listed as rules. Anything seen in the code but not written down is
marked **observed**. "Unknown" means the repo gives no answer.

## Language and toolchain

- Rust, edition 2024, toolchain pinned to the exact version in
  [`rust-toolchain.toml`](../../rust-toolchain.toml) (with `rustfmt` and `clippy`); the workspace
  `rust-version` is in [`Cargo.toml`](../../Cargo.toml). Keep the two in step.
- Formatting is plain `cargo fmt`. There is no `rustfmt.toml` or `clippy.toml` in the repo.
- Clippy warnings are errors (`-D warnings`). Code that runs on only some systems needs `#[cfg(...)]`
  gates so the other systems build without unused-code warnings
  ([CONTRIBUTING.md](../../CONTRIBUTING.md) "Checks").
- The exact commands CI runs are in [testing.md](testing.md).

## Crate layout and layering

| Crate | Role | Source |
| --- | --- | --- |
| `traceflare_vm` | VM service and DTD clients, discovery | design §9.1 |
| `traceflare_store` | Time-indexed session store, immutable snapshots for readers | design §9.1 |
| `traceflare_analysis` | Frame explanation, heap analysis, leak scans | design §9.1 |
| `traceflare_capture` | Live capture from a connected app (not in the design's layout list) | `crates/traceflare_capture/Cargo.toml` |
| `traceflare_ui` | Design system: tokens, theme, canvases, shared components | design §9.1 |
| `traceflare_app` | GPUI application; builds the `traceflare` binary | design §9.1 |

- Only `traceflare_ui` and `traceflare_app` depend on `gpui_kit`. The other crates stay free of GPUI so
  they test headless and isolate the project from GPUI churn (design §9.1; confirmed in each crate's
  `Cargo.toml`). Keep it that way.
- Shared dependency versions go in `[workspace.dependencies]` in the root `Cargo.toml`; crates take
  them with `.workspace = true`.
- The planned crates `traceflare_session` and `traceflare_mcp` and the `probe/` package do not exist
  yet (design §9.1, milestones M6 and M7).

## Performance rules that shape code

- The UI thread never does I/O, parsing or work proportional to session size
  (design §4 "The UI thread stalls", §9.2). Do that on the async runtime or a worker pool.
- Views build only visible rows; row heights are fixed (design §9.3).
- Views that scroll or resize must not rebuild unrelated chrome. Render counters in
  [`perf.rs`](../../crates/traceflare_app/src/perf.rs) exist so tests can assert this.
- Budgets and how they are enforced: [testing.md](testing.md) and design §10.2 to §10.3.

## Dependencies and licences

- A new dependency's licence must be in the allow list in [`deny.toml`](../../deny.toml). `cargo deny`
  runs in CI. See [tech.md](tech.md) and [security.md](security.md).
- `gpui-kit` is pinned with `=` and upgraded only on purpose (design §9.4, `Cargo.toml`).

## Tests

Add tests with every change (CONTRIBUTING.md). How: [testing.md](testing.md).

## Comments, naming, errors, file size

- Comment and doc-comment policy: unknown. **Observed:** modules open with a `//!` summary and public
  items carry `///` docs (see `tokens.rs`, `test_support.rs`).
- Naming: crates are `traceflare_*`, the binary is `traceflare` (rename commit `ec94805`). Further
  naming rules: unknown.
- Error handling policy: unknown. **Observed:** `anyhow` is a workspace dependency.
- File size limit: unknown. The M4 record lists oversized files as deferred cleanups
  ([m4-review.md](../milestones/m4-review.md), "Appendix: deferred minors").
- Visual values: tokens only ([design-language.md](design-language.md)).

## Commits and pull requests

- Commit subjects follow the history: `type(scope): subject`, with the crate as scope. Types seen in
  CONTRIBUTING.md: `feat`, `fix`, `docs`. **Observed** in `git log`: also `refactor`, `test`, `ci`,
  `build`, and a `(#N)` suffix from the merge.
- One change per pull request. Say in the description how you tested it. UI changes get a screenshot or
  a short recording. For anything bigger than a small fix, open an issue first
  ([CONTRIBUTING.md](../../CONTRIBUTING.md)).
- A few commits have no type (for example the notarization commits of 2026-12-17), and no check that
  enforces the style was found.
- The [PR template](../../.github/pull_request_template.md) asks for: what changed, how it was tested, and
  the three check commands ticked.
