# Approved tech

What the project builds on, and what is allowed in. Versions live in the manifests; this page does not
copy them. "Unknown" means the repo gives no answer.

## Platform and language

- Native desktop app for macOS, Windows and Linux, written in Rust (README, design §1). Daily use is on
  macOS; Windows and Linux are built and tested in CI (README).
- Rust edition 2024 on the toolchain pinned in [`rust-toolchain.toml`](../../rust-toolchain.toml); the
  workspace is in [`Cargo.toml`](../../Cargo.toml) (resolver 3, `publish = false`, Apache-2.0).
- CI operating systems: `macos-latest`, `windows-latest`, `ubuntu-24.04`
  ([`ci.yml`](../../.github/workflows/ci.yml)). Linux builds need the packages listed in the README
  "Build from source" and need glibc 2.39 or newer to run.

## UI

- **GPUI through `gpui-kit`**, pinned with `=` in `[workspace.dependencies]` (feature `profiler`; the
  `test-support` feature in `traceflare_app` dev-dependencies). It bundles the GPUI snapshot,
  `gpui-component` and the Lucide icons. Upgrade only on purpose (design §6.1, §9.4).
- Rejected: egui, Tauri, Iced, Slint, Makepad, Xilem (design §6.1). Do not reintroduce them without a
  new decision ([decisions.md](decisions.md)).
- Fonts Inter and JetBrains Mono (SIL OFL) and Lucide icons (ISC) are bundled assets
  ([README](../../README.md) "Licence", design §12.1).
- Tokens and layout rules: [design-language.md](design-language.md).

## Data source

- All app data comes from the Dart VM service (JSON-RPC over WebSocket) and Flutter extensions on top
  of it; apps are found through the Dart Tooling Daemon registry, plus device logs from `adb` and
  `xcrun simctl` (design §5.1, device-log design).
- Supported Flutter: the current stable plus the three before it; CI runs the `jank_lab` fixture on the
  oldest and newest of the range (design §5.3; the matrix in `ci.yml` is the current range). Flutter web
  and release-mode apps are out of scope (design §3).
- The optional in-app `traceflare_probe` Dart package is planned and not in the repo
  (design §6.2, §8.8, milestone M6).

## Rust dependencies in use

The list is the workspace table in the root `Cargo.toml`: `tokio`, `tokio-tungstenite`, `futures-util`,
`url`, `serde`, `serde_json`, `base64`, `regex`, `memchr`, `rayon`, `anyhow`, `log`, `dirs`, `tempfile`,
`criterion` (benchmarks) and `winresource` (Windows icon).

- The design names more as starting points that "the builder can substitute" (`prost`, `zstd`, `rmcp`;
  design §9.4). They are not in the manifests yet.
- How a new dependency gets approved, beyond the licence rule below and opening an issue first for large
  changes (CONTRIBUTING.md): unknown.

## Licences

- Project code: Apache-2.0 ([LICENSE](../../LICENSE)). The future probe package: BSD-3-Clause
  (design §12.1).
- Dependency allow list: Apache-2.0 (and with LLVM exception), MIT, BSD-2-Clause, BSD-3-Clause, ISC,
  Zlib, Unicode-3.0, 0BSD, CC0-1.0. MPL-2.0 only for `dwrote`, `option-ext` and `cbindgen`. GPL, LGPL and
  AGPL are not allowed. Source: [`deny.toml`](../../deny.toml), enforced by `cargo deny check licenses` in
  CI.

## Tooling

- Test fixture app: [`fixtures/jank_lab`](../../fixtures/jank_lab) (Flutter), plus recorded data in
  `fixtures/recordings` and `fixtures/heap`.
- Scripts in [`scripts/`](../../scripts): macOS bundling, DMG, notarization, Linux and Windows
  packaging, release version check, live `jank_lab` test (`jank-lab-it.sh`). Packaging files are in
  `packaging/`.
- Benchmarks use `criterion`; release-mode `budget` tests report timings ([testing.md](testing.md)).
- Distribution formats today: universal macOS DMG, Windows zip, Linux tar.gz
  ([release.md](release.md)). MSI or MSIX, AppImage and `.deb` are planned, not built (design §12.2,
  release-builds design).
