<p align="center">
  <img src="../assets/icon/linux/traceflare-128.png" width="80" height="80" alt="">
</p>

# TraceFlare features

TraceFlare is a desktop profiler for **macOS, Windows and Linux**. Follow a slow Flutter
frame across logs, network requests and garbage collection, or monitor a running Android
release without changing the app.

[Connect](#choose-a-connection) · [Performance](#performance) · [Timeline](#timeline) · [Network](#network) · [Logs](#logs) · [Memory](#memory) · [Android](#android-device-monitor) · [Shortcuts](#keyboard-shortcuts)

> [!NOTE]
> This guide covers the current source build. The v0.1.0 prerelease predates Android
> Device Monitor and Logcat. [Build TraceFlare from source](../README.md#build-from-source)
> to use those tools.

## Choose a connection

| What you want to see | Where to start | What you need |
| --- | --- | --- |
| Flutter frames, CPU profiles, Dart objects, requests and logs | **Connect** → select your app or paste its VM service URL | A Flutter debug or profile build with a reachable Dart VM service |
| CPU, memory, frame pacing and traffic for one Android app | **Connect → Android devices → Monitor app** | An authorized Android device and a running process, including a release build |
| Android system and app logs | **Connect → Android devices → Stream logs** | An authorized Android device over USB or Wi-Fi |

TraceFlare discovers apps started with `flutter run` or `flutter attach`. Enable **Find apps
opened on simulators and devices** in Settings to also discover compatible apps launched
directly on an Android device or a booted iOS simulator. For a physical iPhone, start
with `flutter run` or `flutter attach`. TraceFlare does not monitor iOS release builds.

## Performance

**Why did a frame miss its deadline?** Use a Flutter profile build to measure rendering
performance. Open **Performance** and choose a view.

| View | What you can investigate |
| --- | --- |
| **Frames** | Select a slow frame to see build time, raster time, overlapping garbage collection and a short explanation of the likely cause. |
| **CPU** | Filter by function. Use bottom-up to find expensive functions, top-down to follow callers, or the flame chart to see stacks over time. |
| **Rebuilds** | Enable **Trace widget builds**, repeat an interaction and filter by widget name to find frequent rebuilds. |
| **Raw trace** | Zoom into the UI and raster threads to inspect individual events and their timing. |

## Timeline

**What else happened at the same time?** See frames, slow-frame findings, HTTP requests,
logs, route changes and garbage collections on a shared time axis.

1. Drag across the interval where the problem occurred.
2. Select an event to inspect it in the corresponding tool. The shared time range
   helps you find nearby events without matching timestamps by hand.
3. Double-click the ruler to clear the range.

Watch for capture warnings. They flag unreadable events, failed reads and gaps where
TraceFlare could not keep up with the app.

## Network

**Why did a request fail?** Open **Errors** to narrow the list, then select a request
to inspect its status, timing, headers, error and available request and response bodies.

- Filter requests by URL, host, HTTP method or status group.
- Check WebSocket state, bytes sent and received, and last activity in **WebSockets**.
- Copy a URL, headers, a captured body or a request record as JSON.
- Adjust the per-body and total memory limits in Settings. Large bodies can be
  truncated and older ones can be evicted.

These details come from the Dart VM service. For Android releases, the
[device monitor](#android-device-monitor) reports traffic volume only.

## Logs

**Which message explains the failure?** Search text or use a regular expression, filter
by severity and logger, then open a record to inspect its details. Copy an entry as
JSON or turn on **Follow** to keep the latest messages in view.

**Clear** hides earlier rows, keeps your filters and resets the shared time range.
**Show earlier logs** brings the rows back. Neither action erases the device log buffer.

### Android Logcat

[Connect over USB or wireless ADB](../README.md#android-logcat), then choose **Stream logs**.
This replaces the current connection in that window. Filter Android tags with **Logger**
or search for a process ID such as `[1234]`. Timestamps reflect when the desktop received
each message. Pausing skips incoming messages.

Logcat can include sensitive information from other apps. Review entries before sharing.
Recording stops at approximately 128 MiB per session. **New Session** discards the
in-memory recording.

## Memory

**What is still alive after a screen closes?** Watch Dart heap usage, heap capacity,
external memory, resident memory and garbage collection while repeating an interaction.

- **Classes** shows instance counts on demand.
- **Leaks** highlights suspected leaks and the references keeping objects alive.
  Compare snapshots taken before and after the interaction to see what grew.
- **Snapshot** lets you explore the object tree and see how much memory an object
  keeps reachable.

Taking a heap snapshot pauses the target app while the snapshot is written. Use debug mode to check disposed
controllers and notifiers directly. In profile mode, compare two snapshots instead.

## Android Device Monitor

**How does a release build behave on a phone?** [Authorize the device](../README.md#android-logcat),
open the app on Android, then select **Monitor app**. Search by package or process ID
and choose **Monitor**. Recording starts immediately, without root or a Dart VM service.

| Metric | How to read it |
| --- | --- |
| CPU | 100% represents one fully used core. A multithreaded process can exceed 100%. |
| Resident memory | RSS includes native and shared pages. A warning flags sustained growth over a minute. Growth alone cannot confirm a leak. |
| Presented frames | FPS comes from presentation timestamps for a matching SurfaceView or app window. Keep the app visible. |
| Jank and estimated drops | Long gaps are measured against the app’s recent frame cadence. Animation speed changes can affect the estimate. |
| Received and sent | Live rates and session totals cover processes sharing the Android user ID (UID). URLs, headers and payloads are unavailable. |

Charts show the latest 60 samples, usually two seconds apart. A dash means a reading
is pending or unavailable. [See the measurement rules and thresholds](../README.md#android-device-monitor).

### Compare two builds with CSV

1. Repeat the same interaction on each build, ideally on the same device.
2. Choose **Stop** to freeze the charts or **Export CSV** while recording. Save each
   run under a different filename.
3. Align the two files by `elapsed_ms`. Compare CPU, RSS, frame estimates and byte
   changes over the same interval. Blank cells indicate unavailable readings.

Export includes the full recording, up to 43,200 samples, even after a device disconnects.
**Export before leaving Connect, changing apps or restarting.** Those actions discard
the recording.

## Keyboard shortcuts

| Action | macOS | Windows and Linux |
| --- | --- | --- |
| Open the command palette | ⌘ K | Ctrl K |
| Focus search | ⌘ F | Ctrl F |
| Toggle recording for a connected session | ⌘ R | Ctrl R |
| Take a heap snapshot | ⌘ Shift S | Ctrl Shift S |
| Open another window | ⌘ Shift N | Ctrl Shift N |
| Show keyboard shortcuts outside a text field | ? | ? |

## Try a slow frame

The [jank_lab sample app](../fixtures/jank_lab/README.md) includes reproducible slow
frames, rebuilds, leaks, network failures and log bursts. From the repository root,
with a Flutter target that supports profile mode, run these commands.

```sh
cd fixtures/jank_lab
flutter run --profile --dart-define=SCENARIO=jank
```

Select **jank_lab** in **Connect**, then open **Performance → Frames**. The sample
spends 24 ms in the build phase. Turn on **Raster heavy** in the sample and compare
the raster time on the next few frames.

[Back to TraceFlare](../README.md) · [Install](../README.md#install) · [Command line](../README.md#command-line) · [Report an issue](https://github.com/TraceFlareDev/traceflare/issues/new/choose)
