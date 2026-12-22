# Security and privacy rules

Policy and disclosure live in [SECURITY.md](../../SECURITY.md). This page lists the rules a change
must not break. Each names its source. "Unknown" means the repo gives no answer.

## Reporting and scope (SECURITY.md)

- Never describe a vulnerability in a public issue or pull request. Use GitHub's private
  vulnerability reporting on the upstream repository's Security tab.
- Fixes go into `master`; TraceFlare is a prerelease, so there are no other supported versions.
- In scope: how TraceFlare handles data from Dart VM services, `adb` and `xcrun simctl`, for example a
  malicious app making TraceFlare run commands or read files it should not.

## What the app may connect to and run

- Only addresses from discovery or pasted by the user are used. An address found in a device log is used
  only if it is loopback ([design §8.1](../design/2026-11-18-traceflare-design.md),
  [device-log design §6.7](../design/2026-11-22-device-log-discovery-design.md)). The check is
  `is_loopback_url` in [`devices/marker.rs`](../../crates/traceflare_vm/src/devices/marker.rs).
- Log URLs are written with `VmServiceUri::redacted()` only
  ([`uri.rs`](../../crates/traceflare_vm/src/uri.rs); device-log design §6.7). Do not log a raw VM
  service URL; it carries the auth token.
- Child processes (`adb track-devices`, `adb logcat`, `xcrun simctl ... log`) and `adb forward` entries
  are removed on quit and on SIGTERM, SIGINT and SIGHUP; leftovers from a crash are cleaned at the next
  start, and only those the app recorded itself. Never touch forwards or processes it did not start
  (device-log design §6.7).
- The device watchers must not disturb `flutter run`: log-found apps wait 3 s before first contact
  (device-log design §6.4, §10).

## Data stays on the machine

- No telemetry, no crash-report server, no cloud dependency, and recorded data leaves only when the user
  exports it (design §4 "Data leaving the machine", §12.2, §14.8).
- The planned update check reads the GitHub Releases feed and can be turned off; there is no silent
  auto-update (design §12.2). No update-check code was found in the crates.
- HTTP bodies are copied into the session at up to 1 MB each and 200 MB in total (design §14.11).
- Logcat can contain sensitive data from other apps; the README warns users. Android CSV export omits
  device serials and logs, and the monitor collects no URLs, headers or bodies
  ([README](../../README.md), "Android Logcat", "Android Device Monitor").
- Precedent for fixtures: the M4 heap fixture is a redacted real snapshot with a privacy test
  ([m4-review.md](../milestones/m4-review.md), call 11). A written rule for other fixtures: unknown.

## Dependencies and licences

- Licence allow list and the three MPL-2.0 exceptions (`dwrote`, `option-ext`, `cbindgen`) are in
  [`deny.toml`](../../deny.toml). A new MPL crate "needs a decision, not an edit". GPL, LGPL and AGPL
  dependencies are not allowed (design §12.1).
- Zed's GPL-3.0 application crates must never be copied; read them for ideas only (design §12.1).
- Cargo audit or other vulnerability scanning: unknown. CI runs only `cargo deny check licenses`
  ([`ci.yml`](../../.github/workflows/ci.yml)).

## Release secrets

Full detail: [releasing.md](../releasing.md) ("Secrets", "Protecting the signing secrets").

- The release workflow has no `pull_request` trigger and runs only on `v*` tags and manual dispatch
  ([`release.yml`](../../.github/workflows/release.yml)).
- The macOS job runs in the `release` environment, limited to `master` and `v*` tags. Secrets are never
  printed or written to the workspace; the keychain and key file are deleted at the end of the job.
- Never put a signing secret, API key or certificate in the repo, an issue or a pull request.
- A tag that does not match the Cargo version must not publish (release-builds design, anti-goals).
- Windows builds are unsigned today (README, releasing.md).

## Public repository hygiene

The repository is public (design §12.1). Keep local paths, personal details and secrets out of docs,
commits and pull request text. This is the maintainers' instruction for the knowledge base, not a rule
in an existing repo document.
