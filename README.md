<p align="center">
  <img src="assets/icon/linux/traceflare-128.png" width="128" height="128" alt="TraceFlare icon">
</p>

<h1 align="center">TraceFlare</h1>

<p align="center">
  A native Flutter profiler for macOS, Windows and Linux, written in Rust.
</p>

<p align="center">
  <a href="docs/features.md"><strong>Explore features</strong></a> ·
  <a href="#install">Install</a> ·
  <a href="#build-from-source">Build from source</a>
</p>

<p align="center">
  <a href="https://github.com/TraceFlareDev/traceflare/actions/workflows/ci.yml"><img src="https://github.com/TraceFlareDev/traceflare/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="License: Apache-2.0"></a>
</p>

---

Flutter DevTools lags on big timelines, loses network logs, and leaves you to work out why a
frame janked. TraceFlare is a native desktop app that connects to your running Flutter app and tries to
answer the questions directly: why did this frame jank, what is rebuilding too much, and what
happened around this failed request. Everything is tied together on one time axis, and it stays
smooth with a million log lines.

**Status: early development.** The Connect page, Logs, Network, Performance, Memory and
Timeline tools work today. Still to come: the widget inspector, an optional in-app probe package,
saved sessions, and, on Windows, signing and installers. Daily use happens on macOS; Windows and Linux are built
and tested in CI.

## What it does

[Read the feature guide](docs/features.md) to choose a connection, investigate a slow
frame or compare Android release builds with CSV recordings.

- **Logs** and **Network**: search and filter a million log lines or a hundred thousand requests
  while the app keeps running, with details for every record and body.
- **[Android Device Monitor](#android-device-monitor)** charts CPU, resident memory,
  presented FPS and network throughput for running Android apps, including release builds.
- **[Android Logcat](#android-logcat)** streams device logs over USB or Wi-Fi without requiring
  a running Flutter app.
- **Performance**: frames with their build, raster and GC phases and a one-sentence reason for each
  slow frame; the CPU profile (bottom-up, top-down, flame chart); widget rebuild counts (turn on
  "Trace widget builds" in profile mode); and the raw timeline trace.
- **Timeline**: one zoomable page with frames, requests, logs, route changes, GC and janky-frame
  findings on the same time axis. Click anything to jump to the same moment in the other tools.
  Drag across the page to set the time range; double-click its ruler to clear it. The UI and
  raster threads themselves are on the Performance tool's Raw trace tab. A warning on tool pages
  explains detected capture failures, skipped unreadable events and catch-up gaps. Read failures
  retry automatically; warnings about known data loss stay with the recorded run.
- **Memory**: a live chart of the app's heap, capacity, external memory and RSS with its garbage
  collections; class counts on demand; and heap snapshots you take yourself (the app pauses while
  one is written) that TraceFlare analyses for leaked objects with the path that keeps each one alive,
  and compares with an earlier snapshot to show what grew.
- **Finds your apps**: apps started with `flutter run` or `flutter attach` show up on the Connect
  page by themselves. So do apps you open on a booted iOS simulator or an Android device, without
  `flutter run`. Apps on a physical iPhone appear only when started with `flutter run` or
  `flutter attach` for now.

## Install

Find downloads on the [Releases page](https://github.com/TraceFlareDev/traceflare/releases).
The v0.1.0 prerelease predates the rename and still uses the IsolateScope name.
Build from source for the current TraceFlare features, including Android Device Monitor.
On first launch, TraceFlare copies settings from an earlier installation if present.
The original settings remain in place.
Each release lists these files, plus `SHA256SUMS` to check them:

| Platform | File | Notes |
| --- | --- | --- |
| macOS (Apple silicon and Intel) | `traceflare-<version>-macos-universal.dmg` | Signed and notarized. |
| Windows (x86_64) | `traceflare-<version>-windows-x86_64.zip` | Not signed yet. |
| Linux (x86_64) | `traceflare-<version>-linux-x86_64.tar.gz` | Needs glibc 2.39 or newer. |

Every release is marked as a pre-release.

- **macOS:** open the DMG with a double-click and drag TraceFlare to Applications. The app is signed with a
  Developer ID and notarized by Apple, so it opens without the unidentified-developer warning (macOS
  may still show its one-time "downloaded from the Internet" prompt).
- **Windows:** unzip it and run `traceflare.exe`. The build is not signed yet, so SmartScreen may show
  "Windows protected your PC". Click "More info", then "Run anyway".
- **Linux:** unpack the archive and run `bin/traceflare`. It needs glibc 2.39 or newer (Ubuntu 24.04 or
  Fedora 40 and later) and a few system libraries, including the Vulkan loader and a Vulkan driver
  for your GPU (on Ubuntu or Debian, `mesa-vulkan-drivers` for most GPUs). The `README.txt` in the
  archive lists them.

### Build from source

You need the Rust toolchain from [rustup](https://rustup.rs). The exact Rust version is pinned in
`rust-toolchain.toml` and installs itself on the first build. On Linux, install the build
dependencies first (the same list CI uses):

```
sudo apt-get install -y pkg-config libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libvulkan-dev libx11-xcb-dev libxcb1-dev libfontconfig1-dev libfreetype-dev
```

Then:

```
cargo run --release -p traceflare_app
```

On a Mac, `scripts/bundle-macos.sh --install` builds `TraceFlare.app` with its icon and puts it in
`/Applications`. Quit TraceFlare before re-running it. Without options the script signs ad hoc, so that app runs on the
machine that built it; the release builds use `--universal` and `--sign` (see
[`docs/releasing.md`](docs/releasing.md)).

## Android Logcat

Install [Android SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools)
and enable **Find apps opened on simulators and devices** in TraceFlare settings.

- **USB** — Enable USB debugging in Developer options, connect a data cable and approve
  this computer on the unlocked device.
- **Wi-Fi** — On Android 11 or later, use the same Wi-Fi network as your computer. Enable
  Wireless debugging in Developer options and [pair with Android Studio or ADB](https://developer.android.com/tools/adb#connect-to-a-device-over-wi-fi).
  For the CLI, choose **Pair device with pairing code** and run `adb pair IP:PAIRING_PORT`.
  Enter the code at the prompt. If the device doesn't appear, run `adb connect IP:DEBUG_PORT`
  using the address on the main Wireless debugging screen. The ports can differ.

Check that `adb devices -l` lists the device as `device`. In **Connect → Android devices**,
choose **Stream logs** for the matching serial or network address. This replaces the current
connection in that window. Logcat can include sensitive information from other apps.

In **Logs**, filter by severity, select Android tags in **Logger**, or search for a message
or a PID like `[1234]`. Times reflect receipt on the computer. Pause recording to skip incoming
messages or disconnect to stop streaming. Reconnect from **Connect** after unplugging a device.

**Clear** hides earlier logs and returns to the live end of the stream. It keeps your search
and filters and resets the shared time range. **Show earlier logs** restores the hidden rows.
Neither action clears the device buffer or deletes session data.

Logs stay in memory until you start a new session or close the window. Capture stops at an
estimated 128 MiB of Logcat data per session. Choose **New Session** to clear it.

## Android Device Monitor

Connect over [USB or wireless ADB](#android-logcat). Open the target app on Android, then
choose **Connect → Android devices → Monitor app** for that device. Search by package or
PID and choose **Monitor**. Use **Refresh** if you launched the app after opening the list.
This works without root, app changes or a Dart VM service. It does not monitor iOS releases.

- CPU uses 100% per core. Resident memory (RSS) includes native and shared pages, so it
  differs from the Dart heap.
- FPS measures presentations on a matching SurfaceView or, if none is found, the app
  window. Keep the app visible. This does not measure Flutter build and raster times.
- Jank counts intervals at least 1.5 times the median frame interval in each sample.
  Estimated dropped frames count the extra intervals rounded to the nearest frame.
  Both need at least eight new intervals between 2 ms and 250 ms. Longer pauses are
  excluded. Changes in animation speed can affect these estimates and Android may
  discard older timestamps between samples.
- The memory warning compares four consecutive 15-second RSS averages. Each must rise
  by more than 1 MiB, with overall growth of at least 32 MiB and 10%. Check whether
  memory settles after activity stops. Growth alone cannot establish a leak.
- Received and sent rates and totals cover all processes sharing the Android UID.
  Totals sum observed byte changes and skip gaps and counter resets. No URLs, headers
  or request bodies are collected.

Recording starts automatically. Charts show the last 60 samples about two seconds apart.
A dash means a reading is pending or unavailable. **Stop** or a disconnected device
freezes the recording. Recording also stops at 43,200 samples (about 24 hours).

Choose **Export CSV** during recording or after stopping to save a snapshot of the
whole session. Export before leaving Connect, changing apps or starting again, as those
actions discard the recording. For build comparisons, save each run under a different
filename and compare the same period using `elapsed_ms`. Rows include the process name,
PID, UID, CPU, RSS, FPS, throughput, byte changes and frame estimates. Blank fields
indicate unavailable readings. Device serials and logs are omitted.

## Command line

- `traceflare --version` prints the version.
- `traceflare --connect <vm-service-url>` opens a window and connects it.
- `traceflare --startup-trace` opens the window, opens the command palette, prints one JSON line and
  quits. Times are milliseconds measured from the start of `main()`:
  `{"main_entry_unix_ms":…,"first_paint_ms":…,"interactive_ms":…,"phases":{…}}`.
  `main_entry_unix_ms` is the wall-clock time at `main()` entry, so a script can add the time
  between spawning the process and `main()`. It exits 1 if the palette did not open.
- `traceflare bench-ui <scenario>` replays a scripted interaction over a stress session and prints draw
  time, frame interval and latency as JSON (see `docs/milestones/m3-review.md`).
- `TRACEFLARE_LOG=info|debug|trace` raises the log level (the default shows warnings and errors on stderr).

Settings has a switch for finding apps opened on simulators and Android devices.

## Test app

`fixtures/jank_lab` is a Flutter app with deliberate jank, leaks, failing requests, deep widget
trees and log bursts, for trying the tools against something real.

## Test

```
cargo test --workspace
```

### Release budgets

The performance budget tests (`-- budget`, release mode only) always run and print what they
measured. They fail the build only when `TRACEFLARE_BUDGETS=strict` is set, which is how to run them on
the reference machine:

```
TRACEFLARE_BUDGETS=strict cargo test --workspace --release -- budget
```

Hosted CI runners are slower and noisier than that machine, so CI runs them report-only.

### Live integration test

`crates/traceflare_capture/tests/jank_lab_live.rs` runs the real capture against a running `jank_lab`
(discovery, logs, network, hot restart). It is ignored unless `TRACEFLARE_JANK_LAB=1`. With Flutter
installed and a desktop device available:

```
scripts/jank-lab-it.sh debug     # or: profile
```

The script starts `flutter run --machine` for the fixture, waits for the VM service, runs the
test with `TRACEFLARE_JANK_LAB_VM_URI` set, and stops only the app it started. It prints three
timings: `attach_ms` (`connect()` to the first `Connected` status), `attach_to_data_ms`
(`connect()` to the first live log record in a snapshot) and `first_log_ms` (the `emit_levels`
call to its record in a snapshot). Hot restart is required in debug and skipped in profile.
In profile mode it also checks that slow frames are blamed on the right code. Those checks depend
on the machine, so they fail the run locally but only report on CI (`TRACEFLARE_BUDGETS` overrides this).
Discovery uses your real registry directory and picks the app named `jank_lab`; other Dart
tooling on the machine is ignored. In CI this is the `jank_lab_live` job (Linux, under
`xvfb-run`).

## How it is built

The design, the reasons behind it and the milestone plan are in
[`docs/design/2026-11-18-traceflare-design.md`](docs/design/2026-11-18-traceflare-design.md).
Each milestone has a review record in `docs/milestones/`. The UI uses GPUI, the UI framework of the [Zed](https://github.com/zed-industries/zed)
editor, through `gpui-kit`.

## Contributing

Bug reports, ideas and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first,
and report security problems as described in [SECURITY.md](SECURITY.md). Everyone taking part
follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## Support the project

TraceFlare is free and open source. If it saves you time, you can support its development on
[Ko-fi](https://ko-fi.com/nikakirkitadze). Sponsorship pays for the Apple Developer membership and a
Windows code-signing certificate for signed releases, for test devices, and for maintenance.

## Licence

Apache-2.0, see [LICENSE](LICENSE). Bundled fonts (Inter, JetBrains Mono) are under the SIL Open
Font License. The icons come from Lucide, under the ISC licence.

TraceFlare is an independent project. It is not affiliated with or endorsed by Google or the Flutter
team. Flutter and the related logo are trademarks of Google LLC.
