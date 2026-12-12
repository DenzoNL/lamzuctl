# Footprint audit (M7)

What every shipped binary costs while it sits there, measured on
2026-12-12, what was changed, and what was left alone on purpose. SPEC §4.2
asks for an agent with "no GPU context" and "a few MB" idle; §4.3 lists the
only device polls the agent may do. This audit checks both.

## Method

- **Machine:** Windows 11 (build 26300), i5-13600KF (20 logical CPUs),
  RTX 5070 Ti, one 239 Hz display.
- **Builds:** `cargo build --release` for lamzud, lamzu-app and lamzuctl;
  `--profile plugin` (what `build-plugin.ps1` ships) for the Stream Deck
  plugin. Sizes are the stripped `.exe`.
- **Isolation:** every process got its own `LAMZU_IPC_ENDPOINT`
  (`lamzuctl-audit-*`), `LOCALAPPDATA` and `TEMP`, and `LAMZU_NO_SPAWN=1`,
  so nothing touched the user's agent, its log or the real mouse. lamzud ran
  with `--mock` and `LAMZU_MOCK_QUIET=1` (no simulated battery/DPI events);
  asleep and no-device used `LAMZU_MOCK_SLEEP_AFTER_S=1` and
  `LAMZU_MOCK_ABSENT=1`.
- **Plugin host:** a ~60-line fake Stream Deck (Python, raw WebSocket) that
  accepts the plugin, sends `willAppear` for a DPI key and a status key, and
  then only reads.
- **Window states:** the app was shown but not focused (the user was working
  in another window, and an audit must not steal focus), then minimized with
  `ShowWindow(SW_MINIMIZE)`. Closing the app quits it (SPEC §4.2), so there
  is no "closed to background" state.
- **Per 60 s idle window** (after a 5 s settle):
  - CPU: delta of the process's `TotalProcessorTime` (15.6 ms tick, so
    "0" means "under one tick").
  - Wakeups: delta of each thread's cumulative context-switch count (the raw
    value of `\Thread(*)\Context Switches/sec`, read with
    `PerformanceCounterCategory.ReadCategory()` at both ends), summed per
    process and broken down per thread by `GetThreadDescription`. Every
    context switch in is one wakeup of that thread.
  - Memory, threads, handles: `Get-Process` at the end of the window
    (working set and private bytes).
- **App start:** `lamzu-app --measure-startup` (time to the first presented
  frame), median of 7 runs.
- **CLI:** `lamzuctl info` through the mock agent, median of 20 runs
  (`Measure-Command`).
- **The user's installed agent** (`%LOCALAPPDATA%\Programs\lamzuctl`,
  v0.2.0 from before this audit, real Maya X, the user's own app/plugin
  connected) was only observed with the same counters, never contacted.

The scripts are not in the repository; the method above is enough to repeat
the numbers.

"Before" is master at `b16de86`; "after" is this audit's branch.

## Results

### Binary size (stripped, bytes)

| Binary | Before | After | Change |
|---|---:|---:|---:|
| `lamzud.exe` | 1 475 584 | 976 384 | −34 % |
| `lamzuctl.exe` | 1 940 480 | 1 196 032 | −38 % |
| `lamzu-app.exe` | 30 767 616 | 16 792 576 | −45 % |
| `lamzu-streamdeck.exe` (plugin profile) | 819 200 | 814 080 | −0.6 % |

### lamzud (`--mock`, quiet), per 60 s

| State | | CPU | Wakeups | Threads | Handles | Working set | Private |
|---|---|---:|---:|---:|---:|---:|---:|
| Idle, no clients | before | 0 | 73 (events 65, mock timer 6) | 7 | 159 | 12.1 MB | 1.9 MB |
| | after | ≤ 1 tick | **4** (events 2) | 6 | 158 | 12.0 MB | 1.8 MB |
| App + plugin connected | before | 0 | 73 (events 59, device 7, mock 7) | 9 | 159 | 12.3 MB | 2.1 MB |
| | after | 0 | **8–14** (device 6–8, events 2) | 8 | 158 | 12.4 MB | 2.1 MB |
| Mouse asleep | before | 0 | 70 (events 62, mock 6) | 7 | 155 | 11.4 MB | 1.8 MB |
| | after | 0 | **6** (events 4) | 6 | 154 | 11.5 MB | 1.8 MB |
| No device | before | ≤ 1 tick | 23 (device 14, mock 6) | 6 | 153 | 11.3 MB | 1.8 MB |
| | after | 0 | **15** (device 13) | 5 | 152 | 11.5 MB | 1.7 MB |

With clients connected, the device thread's wakeups are the SPEC §4.3
full snapshot every 10 s (the plugin's keys count as visible). With no
device they are the 5 s re-enumeration. Both are budgeted polls, not idle
waste. The working set is mostly shared system DLLs; the agent's own
memory is the ~2 MB private.

### The user's installed agent (observed only)

v0.2.0 from before this audit, real Maya X, the user's app and plugin
connected: 9 threads, 174 handles, 12.2 MB working set, 2.2 MB private,
CPU under one 15.6 ms tick per 60 s. Wakeups: 236 in one 60 s window
(device thread 166: the 10 s full snapshots over real HID for the visible
clients; event thread 61: the old 1 s read timeout), 32 in a later 30 s
window (event thread only). It loses the 1/s event-thread wakeup once the
new build is installed.

### lamzu-app (connected to the mock agent)

| State | | CPU / 60 s | Wakeups / 60 s | Threads | Handles | Working set | Private |
|---|---|---:|---:|---:|---:|---:|---:|
| Window open | before (unfocused) | 78 ms | 48 123 | 46 | 528 | 73 MB | 75 MB |
| | after (focused) | 63 ms | 42 312 | 46 | 551 | 76 MB | 76 MB |
| Minimized | before | 31 ms¹ | ≈ 59 000¹ | 45 | 526 | 73 MB | 75 MB |
| | after | 63 ms | 52 284 | 45 | 547 | 76 MB | 76 MB |

| | Before (opt 3, thin LTO) | After (opt "z", fat LTO) |
|---|---:|---:|
| First frame, median of 7 | 255 ms | 247 ms |
| Continuous redraw (gallery, spinners on screen), CPU of one core | 29.5–33 % | 27–28 % |

¹ From a 30 s window, doubled. One earlier 60 s minimized window measured
2.6 s CPU, and one "window open" window right after a restore 1.4 s; both
followed a window-state change with the user's pointer possibly over the
window and did not repeat, so they are left out of the table.

The continuous-redraw row is the frame-cost check for choosing the app's
opt-level: the gallery keeps spinners on screen, so gpui redraws the whole
window every vsync (239 Hz here). Opt-level 3, "s" and "z" all landed at
27–33 % of a core with run-to-run noise larger than the differences; the
first frame was 247–257 ms for all of them. Code generation is evidently
not where the time goes; the GPU driver and DirectWrite are the likely
cost.

Where the app's wakeups come from: gpui's `VSyncProvider` thread
(`gpui-pre-windows` 0.3.16, `begin_vsync_thread`) waits on `DwmFlush` and
then calls `RedrawWindow(RDW_INVALIDATE)` on every window, every vsync,
whether or not anything changed, and also while minimized. The main thread
answers each with a `WM_PAINT` that finds nothing to draw. On a 239 Hz
display that is ~280 (vsync thread) + ~400–520 (main thread) wakeups per
second, for ~1 ms of CPU per second. Our own code adds none: the agent link blocks on channels, and the
view's only timer (`MainView::schedule`) is armed for the next spinner,
check-mark fade or highlight deadline and is dropped when there is none.

### lamzu-streamdeck (connected, two visible keys)

| | CPU / 60 s | Wakeups / 60 s | Threads | Handles | Working set | Private |
|---|---:|---:|---:|---:|---:|---:|
| before² | 0 | 0 | 4 | 82 | 7.9 MB | 1.3 MB |
| after | 0 | 0 | 4 | 82 | 6.7 MB | 1.2 MB |

² Measured with a release-profile build (2.0 MB); the shipped
plugin-profile binary differs only in size.

### lamzuctl

`lamzuctl info` through the agent: median 10.6–12.3 ms over 20 runs for
both builds (5.9 ms in a quieter earlier run); start-up and the pipe
round trip dominate, and opt-level "z" changed nothing measurable.

## Idle behaviour, by code reading

Every place a thread can wake without being asked:

| Where | Wakes | Verdict |
|---|---|---|
| lamzud device worker (`worker.rs`, `recv_timeout` to the next deadline) | 120 s health read; 10 s full snapshot while a client is visible; 120 s probe while asleep; 5 s re-enumeration with no device; settle and coalesced re-reads only after events or writes | All SPEC §4.3. Kept. |
| lamzud event thread (`spawn_event_thread`, `read_timeout`) | Was every 1 s, only to check its stop flag | **Changed to 30 s.** Events still wake it at once. |
| lamzud tray (`win32::pump`, `GetMessageW`) | Only on window messages, menu clicks and posted state changes | Kept. |
| lamzud theme follower (`win_dark_menu.rs`) | Only on `WM_SETTINGCHANGE` | Kept. |
| lamzud IPC accept and client threads (`server.rs`) | Block in `accept` / `read_line` / channel `recv` | Kept. The 200 ms sleep only follows a failed `accept`. |
| lamzud `--mock` event timer (`main.rs`) | Every 10 s, also with `LAMZU_MOCK_QUIET=1` | **Not started when quiet.** Mock only. |
| lamzu-ipc client reader thread | Blocks on the pipe | Kept. |
| lamzu-app agent link (`agent.rs`) | Blocks on channels. Connect retries every 100 ms for 3 s, then waits for a user "Retry" | Kept: bounded, and only while connecting. |
| lamzu-app view timer (`MainView::schedule`) | Only up to the next UI deadline | Kept. |
| lamzu-app spinner (`ui::spinner`, repeating animation) | Every vsync while a write takes over 150 ms | Kept: only during writes (~30 % of a core at 239 Hz while shown). |
| gpui `VSyncProvider` | Every vsync while a window exists | Upstream; see above. |
| lamzu-streamdeck connection thread (`agent.rs`) | Reconnect backoff 1 s doubling to 30 s, only while the agent is away; blocks on notifications otherwise | Kept. |
| lamzu-streamdeck tokio runtime | Waits on the WebSocket and channels; `spawn_blocking` workers exit after 10 s idle | Kept. Timer driver removed (no timers). |

## What changed

1. **lamzud event-thread read timeout 1 s → 30 s** (`EVENT_READ_TIMEOUT_MS`
   in `worker.rs`). The timeout never delivered anything: events end the
   read immediately. It only lets a reader notice `stop` after the worker
   drops its device, which happens when the device is gone (the read then
   fails anyway) or the agent quits. A dropped reader can now linger up to
   30 s; anything it still reads is ignored by the generation check, and
   on Windows each HID handle gets its own copy of input reports. Idle
   wakeups: 73 → 4 per minute.
2. **`LAMZU_MOCK_QUIET=1` skips the mock's event timer thread** instead of
   waking it every 10 s to do nothing, so a quiet mock idles like the real
   agent.
3. **Release profile: `opt-level = "z"`, `lto = "fat"`,
   `codegen-units = 1`** (was opt-level 3, thin LTO, 16 units). Sizes in
   the table above. The plugin profile now only adds `panic = "abort"`.
   Cost: release builds link slower (a full release build of the workspace
   took ~3.5 min here); debug builds are unchanged.
4. **Plugin: tokio's `time` feature moved to dev-dependencies.** Only the
   tests use tokio timers; the shipped runtime no longer carries a timer
   driver.

Protocol behaviour, settle timings, poll intervals and the IPC protocol
are unchanged.

## Left as-is, on purpose

- **gpui's per-vsync wakeups** (above). Fixing them means patching
  `gpui-pre-windows` (skip `RedrawWindow` for windows with nothing to
  draw, park the thread while minimized). Worth raising upstream; not worth
  a fork. The app is only running while someone uses it: closing it quits
  (SPEC §4.2).
- **`panic = "unwind"` in release.** `panic = "abort"` would take lamzud to
  714 KB and lamzuctl to 861 KB, but a panic in one lamzud client thread
  would then kill the tray and the device worker too. Cargo cannot set
  `panic` per package, so the CLI keeps unwind as well.
- **No-device re-enumeration every 5 s** (SPEC §4.3 fallback). An OS
  hotplug notification (`CM_Register_Notification` on Windows, udev on
  Linux) would remove it; that is a feature, not a trim. The mock's
  enumeration is free, so the cost of a real hidapi enumeration every 5 s
  is not in these numbers.
- **App memory (~75 MB private).** D3D11, DirectWrite and gpui's atlases;
  the binary's size barely moves it.
- **gpui-kit default features.** `x11` and `web-threads` do nothing on
  Windows; `assets` is the fallback for kit icons we do not redraw.
- **`fake-device` in the shipped lamzud.** It is what `--mock` serves; the
  fake mouse is a few KB.
