# lamzuctl desktop — product & technical spec

Status: **draft v0.1** (2026-12-12). Decisions marked **[decided]** are settled; **[open]** items need an answer or an experiment before the relevant milestone.

## 1. Purpose

A small, fast, native, cross-platform (Windows, Linux, macOS) configurator for Lamzu mice that replaces the official web driver for day-to-day use. It works without a Chromium browser and without a hosted website, and it works on Linux.

Design principles, in priority order:

1. **Honest.** Show only what the device reports. Never invent a value. Say what lives on the mouse and what lives only on this PC. When a control is unavailable, say why.
2. **Immediate.** A change is written to the mouse as soon as it's made, then confirmed by reading it back. There is no Save button, and undo is always available.
3. **Quiet.** One window, one accent colour, no decoration that doesn't carry information. Writing a setting is visible but never loud.
4. **Cooperative.** The GUI, the Stream Deck plugin, the CLI and the tray never fight over the mouse.

## 2. Scope

| v1 | Later | Out of scope |
|---|---|---|
| Device status: model, connection, battery and charging, firmware, sleeping | Button remapping | Firmware update |
| Onboard profiles (3 on the Maya X, verified on hardware): switch, app-side names. Reset is dropped from v1. | Macros | Dongle pairing |
| DPI stages: count, values, X/Y split, LED colours, active stage | DPI LED and dongle LED effects | Adaptive DPI, Glass Mode, Sensor Offset (not reverse-engineered) |
| Polling rate, lift-off, debounce | Profile import/export (JSON) | Factory reset (CLI only, behind confirmation) |
| Motion sync, angle snapping, angle tune, ripple control, High-Speed/Competition mode, 20K FPS | Low-battery notification | |
| Sleep time | | |
| Tray quick actions | | |
| Stream Deck plugin as a thin client | | |
| CLI, works with or without the agent | | |


### 2.1 Backlog from the OpenLogi review (2026-12-12)

OpenLogi (https://github.com/AprilNEA/OpenLogi) is a Rust/GPUI configurator for Logitech devices with the same agent + GUI + CLI split as ours. The owner chose to defer all of its extras until after the first release. They're ranked here:

1. **Switching profile per application.**
   - The agent watches the focused app and sets the active profile (cat 0x00, op 0x05).
   - A manual change from the tray, Stream Deck or the mouse pauses auto-switching until focus moves.
   - Focus changes are debounced, because the wear cost of profile writes is unknown.
   - Rules are saved on the PC only.
   - Windows and macOS first, then X11. Wayland is labelled as limited.
2. **CLI `--json` output and stable exit codes,** plus a read-only `lamzuctl diag` / "Copy diagnostics" that feeds the "Report this model" link.
3. **Low-battery notice,** once per discharge cycle, and an **opt-in update check** with no background polling.
4. **Optional on-screen DPI/profile indicator,** drawn by the agent from push events and off by default.

Deliberately not doing:
- **Software button remapping through a virtual keyboard or input hook.** It needs invasive OS permissions and fights onboard profiles.
- **Battery history graphs.** Battery events only arrive on reconnect, so the curve would be mostly invented.
- **A host config file as the source of truth for device settings.** The mouse is the truth.

## 3. Hardware and capabilities

- **Test hardware:** Maya / Maya X and a 4K/8K dongle. Other models are "should work, unverified" until someone reports otherwise.
- **[decided] Per-model capability table.** `lamzu-core` has its own capability table per model (VID/PID). It is derived from the official web app's model config (`lamzu.net/Config/env-models.json`), but the file itself is not vendored. Each entry has:
  - max DPI
  - polling-rate options, wired and per dongle type
  - sleep-time option set: 10 s–30 min on older models, 1/5/10/15/20/25 min on newer ones
  - flags: 20K FPS, angle tune, X/Y split, legacy protocol (`IsCompx`)
- **[decided] Capability rules in the UI:**
  - **Not supported by this model:** the control is hidden.
  - **Supported, but blocked by another setting:** the control is disabled, with a one-line reason. Example: 20K FPS needs Competition mode (from the web app source). Leaving Competition also turns 20K FPS off, and turning X/Y split off rewrites each stage with Y = X. The app source has no polling-rate rule.
  - **Option lists depend on the connection type.** The 8K options appear only on the 8K dongle, or wired on 54H20/LM20 models.
- **[decided] Settings are per profile.** Every performance and sensor command in the protocol takes a `profile_id`, so the whole settings pane belongs to one profile.
- **[open] Profile and stage limits:**
  - Profiles: the web app source shows 3 on this family (4 on Atlantis-type). Our code assumed 5. Verify on hardware in E5. The UI renders whatever count the capability table gives.
  - DPI stages: at most 5 (from source). The stage count is part of the 0x01 write.

## 4. Architecture

### 4.1 Crates [decided]

```
crates/lamzu-core        protocol, transport trait (hidapi + mock), discovery, capability table,
                         DeviceState snapshot, typed errors, cross-process file lock
crates/lamzu-ipc         message types (serde) + blocking/async client; versioned
crates/lamzud            background agent: owns the device, tray icon, IPC server
crates/lamzu-app         gpui + gpui-kit GUI; IPC client only
crates/lamzu-streamdeck  Stream Deck plugin; IPC client only
crates/lamzuctl          CLI; IPC client, falls back to direct access via lamzu-core
```

`lamzu-core`'s device access (controller, discovery, transport, lock, fake
mouse) sits behind its default `hid` feature. The workspace dependency turns
default features off; `lamzud` and `lamzuctl` opt in, so `lamzu-ipc`, the GUI
and the Stream Deck plugin don't link hidapi.

### 4.2 The agent (`lamzud`) [decided]

- A per-user background process, started at login. It is **not** a system service and needs no admin rights.
- It is the only process that talks to the mouse under normal use.
- It owns:
  - **The device worker:** one thread that holds the HID handle and serialises every transaction.
  - **The poll scheduler.**
  - **The tray icon.** It uses `tray-icon`; on Linux it uses the KSNI backend.
  - **The IPC server.**
- It has no GPU context, and idle memory should be a few MB.
- The GUI is a separate process, opened from the tray or the launcher. Closing it quits it completely; the agent stays.
- If the GUI starts and the agent isn't running, the GUI starts it.
- The cross-process file lock stays as a safety net for the CLI's direct mode, and for anything else that might touch the device.

**Why it's separate from the GUI:**
- No resident GPU renderer.
- The tray doesn't depend on gpui's event loop, which has no tray support.
- The GUI can crash or upgrade without the Stream Deck losing state.

### 4.3 Polling budget [decided, tunable]

| Situation | Device reads |
|---|---|
| A client is subscribed and visible (GUI focused, Stream Deck key visible) | Full snapshot every 10 s |
| Only tray or background subscribers | Battery and active profile every 120 s |
| After any write | Read back just the affected setting, plus active profile and DPI stage |
| Mouse asleep (commands stay at status 0xA0 for ~450 ms) | Nothing. Wait for the `04 06 01` link-up event; a probe every 120 s as a fallback. Queries neither wake nor keep the mouse awake (E2). |
| No device | Re-enumerate on OS hotplug notification where available, otherwise every 5 s |

- Enumeration is cached, and devices are re-enumerated only on error or hotplug.
- **Push events (hardware-confirmed on the Maya X, E1).** The device sends 8-byte input reports (ID 4) on a second vendor interface: MI_01, usage page 0xFFA0. Commands stay on MI_02, usage page 0xFFFF. Event types:
  - DPI changed (stage, X, Y)
  - profile changed
  - battery (percentage, charging)
  - link (mouse asleep or back)
  - lift-off
  - polling rate
  - performance mode
- **The agent is event-driven:**
  - It holds a read handle on MI_01.
  - It applies events directly to its `DeviceState`.
  - It does a full re-read on "profile changed" and on "link back".
  - The polling table above becomes a fallback, with a single slow health check every 120 s.
- **Settling after a profile switch [decided, HW 2026-12-12; PROTOCOL.md §3.3, §6.2].** A profile switch from the host makes the mouse re-link its radio: 0xA0 for 0 to ~1 s+, then `04 06 01` + `04 A5`, sometimes twice. The "asleep" rule above must not fire on that.
  - A set-active-profile write opens a settle window of 2.5 s (`PROFILE_SWITCH_SETTLE`). Every `04 06 01` / `04 A5` opens or extends one too (`LINK_UP_SETTLE`, 2.5 s). The agent's event thread does this directly, so a read already in progress benefits.
  - While the window runs, persistent 0xA0 on any target-2 command keeps being re-read every 15 ms. Only after the deadline does it mean "asleep".
  - The profile read-back returns as soon as the new profile shows. The `set` reply carries the new profile at once, with that profile's cached DPI stages and polling rate. Its sensor settings, X/Y split and sleep time follow in one re-read, published as `state.changed` with `cause: write` and the writer's `origin_client`.
  - Re-read triggers (link up, profile changed, 0xA5) are coalesced into one full re-read. It runs 1 s after the last trigger (`Timings::reread_coalesce`), and no more than 3 s after the first.
  - Link-ups provoked by the agent's own switch (6 s window) cause no re-read beyond that one.
  - A `04 06 00` inside a settle window is not believed. The coalesced re-read decides, and it still reports a mouse that really fell asleep once the window ends.
  - Clients never see `asleep` or an error caused by settling.
  - The Stream Deck plugin serialises its sets. A press while one is in flight builds on the pending target, so a cycle goes 1 → 2 → 1. Only the latest queued press is sent, and the pending value shows dimmed until confirmed.

### 4.4 Transport [decided]

- **Windows:** a named pipe, `\\.\pipe\lamzuctl-<user-SID>`. It rejects remote clients and has a DACL restricted to the current user.
- **Linux:** `$XDG_RUNTIME_DIR/lamzuctl.sock`.
- **macOS:** `~/Library/Caches/lamzuctl/lamzuctl.sock`.
- Unix sockets use mode 0600. All platforms go through the `interprocess` crate.
- Single-instance enforcement for the agent: a lock file held for the process lifetime. A stale socket file is never treated as proof that the agent is alive.

## 5. IPC protocol v1

Newline-delimited JSON-RPC 2.0. Every message carries the full state it refers to, so clients never need to ask the device anything.

| Method / notification | Direction | Payload |
|---|---|---|
| `hello` | C→S | `{proto: 1, client: "app"\|"streamdeck"\|"cli", version}` → `{proto, agent_version}`. On a major mismatch the agent answers with an error and the client shows "Update lamzuctl". |
| `devices.list` | C→S | → `[DeviceInfo{id, model, connection, capabilities}]` |
| `state.get` | C→S | `{device?}` → `DeviceState` |
| `subscribe` | C→S | `{topics: ["state","devices"], visible: bool}`. The `visible` flag feeds the poll scheduler. |
| `visibility` | C→S | `{visible: bool}` |
| `set` | C→S | `{device?, profile?, change: Setting}` → `DeviceState` (after read-back) or error `{code, message, reverted_value}` |
| `refresh` | C→S | `{device?}` forces a full re-read. |
| `state.changed` | S→C | `{device, state: DeviceState, cause: "poll"\|"write"\|"event", origin_client?}` |
| `devices.changed` | S→C | `{devices}` |

- **Typed `Setting` enum:**
  - `ActiveProfile(u8)`
  - `ActiveDpiStage(u8)`
  - `DpiStages(Vec<DpiStage>)`
  - `DpiColor{stage, rgb}`
  - `PollingRate(Hz)`
  - `LiftOff(Lod)`
  - `Debounce(ms)`
  - `MotionSync(bool)`
  - `AngleSnap(bool)`
  - `AngleTune(i8)`
  - `Ripple(bool)`
  - `PerformanceMode(HighSpeed|Competition)`
  - `Fps20k(bool)`
  - `SleepTime(secs)`
  - `ResetProfile`
- **Error codes:**
  - `not_found`
  - `asleep`
  - `disconnected`
  - `unsupported`
  - `blocked{reason}`
  - `invalid_argument`
  - `device_error`
  - `stale_response`
  - `busy`
- **Versioning:** `lamzu-ipc` is the single source of truth. The plugin is distributed through Elgato's marketplace, separately from the app, so it must tolerate unknown fields and treat any `proto` mismatch as "Update lamzuctl".

### 5.1 As implemented in M2 (2026-12-12) — supersedes the table above where they differ

`crates/lamzu-ipc` is the source of truth. Differences from the original sketch:

1. **Snapshots instead of bare state.** `state.get`, `set` and `refresh` return `Snapshot {device, link: connected|asleep|disconnected, state?}`. `state.changed` also carries `link`, and its `state` is optional. `state.get` only fails with `asleep` if the mouse hasn't been read once since the agent started; otherwise it returns the last-known state with `link: asleep`.
2. **`set` returns `SetResult`.** That is the snapshot plus `profile` and the `applied` value, because settings of an inactive profile aren't part of `DeviceState`.
3. **Errors.** Each error has a numeric JSON-RPC code, with the stable string code in `error.data.code`. Codes added: `not_applied` and `protocol_mismatch`. `blocked` carries `data.reason`.
4. **Handshake and settings.**
   - `hello` returns a `client_id`, which `state.changed` echoes as `origin_client`.
   - `change` is `{"ActiveProfile": n}` or any core `Setting`.
   - Core settings added beyond the sketch: `DpiStageCount`, `DpiStageValue`, `XySplit`.
   - **`ResetProfile` is not offered.** Profile reset (cat 0x00, op 0x0D) is on the PROTOCOL.md §13 blocklist. **[decided]** Reset profile is dropped from v1 (2026-12-12).
5. **`devices.list` entries** add `product`, `vendor_id` and `product_id`. `id` is `"vid:pid"`.
6. **Endpoint security (Windows).**
   - The pipe is `\\.\pipe\lamzuctl-<SID>`, and remote clients are rejected (interprocess =2.4.11).
   - It has a protected DACL that grants only the current user.
   - **Known gap:** the server's identity isn't checked, so another process run by the same user could take the pipe name first.
7. **Shutdown (M6).** `agent.shutdown` (no params, result `null`) answers first, then the agent sends `agent.shutting_down {reason: "request"|"tray"}` to every subscriber, whatever its topics, waits up to 1 s for it to be written, and exits. Tray "Quit" sends the same notice. A client that receives it must not restart the agent by itself: the app shows "The lamzuctl agent is not running" with a "Start agent" button; the plugin keeps retrying the connection and starts the agent only on a key press, as before. `lamzuctl agent stop` uses it and waits until the endpoint is gone. Additive: `PROTO_VERSION` stays 1; an older agent answers `method_not_found`.
8. **Environment variables.**
   - `LAMZU_IPC_ENDPOINT` overrides the endpoint for tests.
   - `LAMZUCTL_AGENT_ONLY=1` turns off the CLI's direct fallback.
   - `lamzuctl --direct` forces direct access.

Measured on the Maya X with the 8K dongle:
- `info` takes 17–38 ms through the agent, versus about 1.1 s directly.
- lamzud at idle: 0 CPU, about 2 MB private memory, 1.4 MB binary.

Follow-ups:
- Over a wired connection, the agent reports dongle firmware as 0.0.0.0 (it should hide that field).
- No OS hotplug notifications yet; discovery polls every 5 s.
- Linux and macOS IPC and tray code is cfg-gated and has never been compiled.

## 6. Information architecture

One window. Default size 720×600, minimum 480×520.

```
┌──────────────────────────────────────────────────────────────┐
│ Maya X   ● 8K Dongle   ▮▮▮▯ 72%   fw 1.3.2          [⋯]      │  device header
├──────────────────────────────────────────────────────────────┤
│ Profile  [ 1 | 2 | 3 ]           Valorant [pc]  Stored on mouse │  profile bar
├──────────────────────────────────────────────────────────────┤
│ SENSITIVITY   DPI stages, X/Y split                          │
│ PERFORMANCE   Polling rate, Lift-off, Debounce               │  settings pane
│ SENSOR        Motion sync, Angle snap, Angle tune, Ripple,   │  (one scroll column,
│               Performance mode, 20K FPS                      │   ~560 px wide)
│ POWER         Sleep after                                    │
└──────────────────────────────────────────────────────────────┘
```

- **[decided] The profile bar is the mouse's active profile.** Selecting profile 3 makes profile 3 active on the mouse and shows its settings. We don't offer "view or edit an inactive profile". It would split one concept into two, and you couldn't feel what you're editing. Revisit if users ask.
- **Profile names, and anything else that exists only in the app**, are marked with a laptop glyph. The tooltip reads "Saved on this PC only".
- The `⋯` menu holds (not built in M5; Ctrl/Cmd+R refreshes meanwhile):
  - Refresh
  - Settings: theme, start at login, tray behaviour
  - About

There is no left sidebar in v1. There are four sections and one profile dimension, and a sidebar would only add navigation without adding information. When buttons, macros and lighting arrive, the settings pane gains a section tab strip (Performance · Buttons · Lighting) under the profile bar.

### 6.1 Controls per setting

| Setting | Control | Notes |
|---|---|---|
| DPI stages | Vertical list of stage rows: LED swatch, value + "DPI", active marker. Click a row to make it active; double-click, Enter or the pencil to edit the value inline. `+ Add stage`, remove on hover. | Typed numeric input, step 50 (the model's step), clamped to max DPI. With X/Y split on, each row shows X and Y fields. Arrow keys ±50, Shift ±100. |
| DPI LED colour | Swatch opens a colour popover: preset LED colours plus a hex field. | |
| Polling rate | Segmented control when there are ≤5 options, otherwise a select. | Helper text: "Higher rates use more battery." (the mockup's shorter copy: the longer line wrapped next to five options) |
| Lift-off | Segmented: 0.7 mm / 1 mm / 2 mm. | |
| Debounce | Stepper in ms. | |
| Toggles | Switch. | Each has one muted line of helper text explaining the trade-off, e.g. "Motion sync aligns sensor reads with polling; adds ~0.5 ms delay." |
| Angle tune | Stepper in degrees, signed. | |
| Performance mode | Segmented: High-Speed / Competition. | Disabled options carry their reason. |
| Sleep after | Select of the model's option set. | |

### 6.2 As implemented in M5 (2026-12-12)

- **Reset profile is dropped from v1** (decision 2026-12-12): profile reset stays on the PROTOCOL.md §13 blocklist and no core API is added. See §7.2.
- **Header:** model, then link dot + connection, battery glyph + %, mouse firmware, unlabeled (mockup A). Dongle firmware is never shown. Asleep/Disconnected replace the connection label and hide the battery.
- **Footer** (28 px): "Changes are written to the mouse as you make them" (or "Read-only until the mouse answers again") and the USB IDs in mono.
- **DPI stages:** radio dot, muted LED swatch (mockup LED tokens; the mouse still stores the pure value), "Stage n", "Active" tag, value in Geist Mono right-aligned with a separate muted "DPI". Click = make active; double-click, Enter or the pencil = inline edit (value selected, right-aligned, step 50, clamped to `MIN_DPI..max_dpi`, Enter/blur commits, Esc cancels); remove (×) on hover; "Add stage" under the list with the DPI range. With X/Y split on the editor shows X and Y fields. Arrow keys in the editor step ±50; Shift ±100 is not done (gpui-kit's step function can't see modifiers).
- **DPI list keyboard:** ↑/↓/Home/End move a keyboard cursor (focus ring), Space makes that stage active, Enter edits. Arrows don't write, so holding ↓ doesn't spam the mouse.
- **Colour popover:** seven preset swatches (red, green, blue, yellow, magenta, cyan, white) and a hex field (Enter applies).
- **Write feedback:** a 12 px spinner (after 150 ms) or check (fades over 1.2 s) just left of the control, outside the layout so nothing reflows; failure line in the danger colour under the label; external changes tint the row for 1 s.
- **Not yet built:** profile names (laptop glyph), the `⋯` menu (settings, about), reduced-motion, Linux permission-denied state (the agent doesn't report it separately yet).

## 7. Interaction rules

### 7.1 Writing settings [decided]

1. **The UI updates optimistically.**
2. **Numeric inputs commit on Enter or blur.** Steppers and arrow keys are debounced (~250 ms).
3. **A row has four states:**
   - **idle**
   - **writing:** a 12 px spinner beside the value, shown only if the write takes longer than 150 ms
   - **confirmed:** a check that fades out after 1.2 s
   - **failed:** the value reverts, and an inline one-line reason appears under the row until the next interaction
4. **A setting counts as confirmed only after the agent reads it back.** A value the device clamps or rejects is shown as the device's value, with a note.
5. **Undo:**
   - Ctrl/Cmd+Z undoes the last confirmed write, and Shift+Ctrl/Cmd+Z redoes it.
   - The stack lasts for the session and covers the current device.
   - An undo is itself a write, with the same feedback.
6. **External changes** (a mouse button, the Stream Deck, the CLI) update the UI in place with a brief highlight on the changed row. They are not added to the undo stack.

### 7.2 Destructive actions

- **Reset profile:** dropped from v1 (2026-12-12). Profile reset is on the PROTOCOL.md §13 blocklist, and a confirmed core API isn't worth it for v1: every setting can be changed (and undone) individually.
- **Factory reset:** not in the GUI.

## 8. States [decided]

| State | Header | Settings pane |
|---|---|---|
| Connected | Model, connection, battery, firmware | Live |
| Writing | — | Per-row feedback (§7.1) |
| Mouse asleep: dongle present, mouse silent | "Asleep" instead of battery | Last-known values dimmed and read-only. Banner: "Mouse is asleep. Move it to wake it." |
| Disconnected after having been seen | "Disconnected" | Same as asleep, with "Reconnect the mouse or its receiver." |
| No device ever seen | — | Empty state: mouse outline, "No Lamzu mouse or receiver found", Retry, and on Linux a link to the udev setup |
| Agent not reachable | — | Full-window: "Starting lamzuctl agent…". If it fails after 3 s: error and Retry. |
| Unknown model | Model shown as "Lamzu device (PID 0x…)" | Only the conservative common capability set. Link: "Report this model". |
| Linux permission denied | — | Explains the udev rule and gives the one-line install command |
| Protocol mismatch | — | "This version of lamzuctl doesn't match the running agent. Restart lamzuctl." |

## 9. Tray (owned by `lamzud`)

- **Tooltip:** "Maya X · 72% · Profile 2 · 800 DPI". When asleep: "Maya X · asleep".
- **Clicks [decided 2026-12-12]:** right click opens the menu; a left double click opens the app (bringing a running `lamzu-app` to the front instead of starting a second one); a single left click does nothing.
- **Menu:**
  1. Header line: model and battery
  2. Profile radio group, 1–N, with app-side names
  3. DPI stage radio group for the active profile
  4. Start at login ✓ (HKCU `Run` value `lamzuctl` = the quoted path of the running `lamzud.exe`; checked when that value starts this executable)
  5. Quit: announces `agent.shutting_down` (§5.1) first, so the app doesn't restart the agent
- Platforms without double-click events (Linux, macOS) keep an "Open lamzuctl…" item.
- **Icon:** monochrome, using the platform's template-image convention. At ≤15% battery it shows a low-battery variant and sends one notification per discharge cycle.

## 10. Stream Deck plugin (thin client)

- **The plugin is a Rust IPC client only, with no HID access.** It subscribes to `state` and renders keys from `state.changed`. Keys send `set` and never poll.
- **Actions:**
  - Profile: set a profile, or cycle
  - DPI: set a stage, cycle, or step up/down
  - Status: battery and DPI display
- **Agent not running:** key title "lamzuctl" with the alert overlay. Pressing it tries to start the agent from its installed location; if the agent isn't installed, it opens the download page.
- **Version mismatch:** the key shows "Update lamzuctl".

### 10.1 As implemented in M3 (2026-12-12)

- **Actions:** `…lamzuctl.profile` (`press`: cycle over `selectedValues`, empty = all, or set `profile`), `…lamzuctl.dpi` (`press`: cycle, set `stage`, up, down; up/down stop at the ends) and `…lamzuctl.status` (battery bar + current DPI; a press sends `refresh`). The 1.x mode-based `…lamzuctl.action` stays, hidden from the action list, so existing keys keep working.
- **Connection:** a dedicated thread owns the blocking `lamzu-ipc` client: `hello`, `subscribe` (`state` + `devices`, with the current visibility), `devices.list`, `state.get`, then it forwards notifications. When the agent is missing or goes away it retries after 1 s, doubling to 30 s; launching the agent resets the backoff. `set`/`visibility`/`refresh` run on tokio's blocking pool. No polling anywhere.
- **Visibility:** `true` while at least one key is on screen (`willAppear`/`willDisappear`).
- **Asleep:** the key shows the last known value dimmed with "asleep"; a press shows the Stream Deck alert and sends nothing. `not_applied`, `blocked` and other errors: alert, and the plugin log gets the code and `reason` / `reverted_value`.
- **Agent not running:** title "lamzuctl" over a warning image. A press starts lamzud from `LAMZUD_PATH`, the install folder set in the Property Inspector (a global setting), `%LOCALAPPDATA%\Programs\lamzuctl\lamzud.exe`, then `PATH`; otherwise it opens <https://github.com/DenzoNL/lamzuctl/releases>. A press on "Update lamzuctl" opens the same page.
- **Multiple devices:** the plugin follows the agent's current device; the 1.x per-key device selector is gone.
- **Size and idle cost** (Windows, 3 keys visible, 60 s): CPU 47 ms → 0 ms (below the 15.6 ms timer resolution), private memory 1.4 → 1.3 MB. The binary is 1.37 MB → 0.82 MB, but only because of the new `plugin` build profile (`opt-level = "z"`, fat LTO, `panic = "abort"`). With the same profile the IPC client is bigger than the old direct-HID code (0.82 MB vs 0.59 MB), mostly serde and std threading/channel code for full `DeviceState` snapshots.

## 11. Experiments before building [open]

| # | Question | How | Owner |
|---|---|---|---|
| E1 | ~~Do push events fire on hardware?~~ **Done 2026-12-12: yes, through the 8K dongle.** Events seen: DPI, link up/down (sleep and cable), battery, and 0xA5 link identity. No profile event was seen; the Maya X has no profile button. See PROTOCOL.md §4. | `cargo run -p lamzu-core --example listen` | Done |
| E2 | ~~Does polling delay auto-sleep or wake the mouse?~~ **Done 2026-12-12: no.** With a battery read every 10 s and sleep set to 60 s, the mouse still fell asleep on schedule, and about 20 queries to a sleeping mouse didn't wake it. | Read-only probe | Done |
| E3 | ~~Can `tray-icon` (KSNI on Linux) and gpui coexist, and can a plain agent show a tray icon on all 3 OSes?~~ **Done 2026-12-12 (Windows).** `lamzud` tray agent with `tray-icon` =0.28.0 and a bare Win32 message loop (`unsafe` confined to one module): 0.49 MB binary, ~1.6 MB private memory, 0 CPU. The single-instance lock works; "Open lamzuctl…" spawns the app. Not yet tested: Linux (KSNI), macOS. | A throwaway spike in `lamzud` | Done (Windows) |
| E4 | ~~Does gpui-kit's current release run on Wayland + NVIDIA and on Windows with DX11? Measure binary size and cold start.~~ **Done 2026-12-12 (Windows).** gpui-kit =0.13.0 (pins gpui-pre =0.3.16, a Longbridge snapshot of Zed, not the official gpui 0.3.0 crate) builds and renders on Windows 11 DX11. Clean release build ~2 min; stripped binary ~30 MB; first frame ~280 ms; idle ~65 MB working set, 0 CPU. Themes load from JSON with dotted keys, mapped from `theme.rs`. Geist and Geist Mono bundled (OFL). Not yet tested: Wayland + NVIDIA, macOS, AccessKit. | A hello-window spike | Done (Windows); Linux run pending |
| E5 | ~~The exact write layouts for each v1 setter, checked on the Maya X~~ **Done 2026-12-12 with M1** (profile 3 written and restored). See PROTOCOL.md §2.3, §7, §10.3, §11. | Write each one, read it back, and compare with the web app's view | Done |

## 12. Visual design

**[decided] Direction: "Quiet instrument", with units inside the values** (the "A + B" variant in the mockup: https://claude.ai/artifact/ETV3Q8aaTy2Gej2unjpUiz).

- **Header:** "Maya X" plus one muted line: link dot, connection, battery glyph and %, firmware. No field labels.
- **Type:** Geist for the UI, Geist Mono with tabular numerals for every value. Units are inside the value with fixed decimals: "4000 Hz", "1.0 mm", "2 ms".
- **Colour:** neutral warm greys, with an ink accent (in dark mode the accent inverts to near-white). The DPI LED swatches are the only colour.
- **Layout:** sections are separated by hairlines, with a 560 px column, 28 px rows, a 4 px grid, and radius 6 on controls only.
- **Icons:** Lucide at 16 px, stroke 1.5.
- **Themes:** light and dark are both first-class and follow the OS. The owner prefers dark.
- **Light tokens:** bg #FAFAF9, surface #FFFFFF, border #E7E5E4, text #1C1917, muted #78716C.
- **Dark tokens:** bg #111110, surface #1A1A19, border #2A2A28, text #EDEDEC, muted #8F8D88.

These apply to both directions:
- Tokens live in one Rust module (`theme.rs`) and are mapped onto a custom gpui-kit theme.
- Spacing uses a 4 px scale, with about 4 type sizes, tabular numerals for every value, and units on every value.
- One icon family.
- **Anti-vibecode checklist:**
  - no gradients or glows
  - no box around every setting
  - no emoji
  - no fake data
  - every state designed
  - disabled controls explain why
  - visible focus rings
  - specific copy instead of hype
  - motion only to confirm a change
- **Component gallery:** a hidden window (`--gallery`) that renders every component in every state. It's built before the screens and kept in sync.

## 13. Keyboard and accessibility

- 1–N select a profile, unless a text field is focused.
- ↑/↓ move between DPI stages, Enter edits, Esc cancels.
- Ctrl/Cmd+Z undoes, Shift+Ctrl/Cmd+Z redoes, Ctrl/Cmd+R refreshes, Ctrl/Cmd+, opens settings.
- Full tab order with visible focus.
- Controls have AccessKit roles and names. Test with NVDA, Orca and VoiceOver before 1.0.
- Respect the OS reduced-motion setting and its light/dark preference by default.

## 14. Platforms and packaging

| OS | Package | Autostart | Notes |
|---|---|---|---|
| Windows 10/11 | NSIS setup via `cargo-packager` (`scripts/package.ps1`), portable zip; winget later | HKCU Run key | Needs DX11 |
| Linux | Build from source (`packaging/linux/README.md`); no release artifacts, distros package it themselves | Compositor autostart (e.g. Hyprland `exec-once`) | `packaging/linux/70-lamzu.rules` (hidraw `TAG+="uaccess"`). CI builds, lints and tests the workspace on Ubuntu; never run on hardware. |
| macOS | dmg, notarized | LaunchAgent / SMAppService | hidapi opened non-exclusive |

- **[decided] Version pinning:** gpui and gpui-kit are pinned to exact versions and upgraded on purpose. gpui-kit is wrapped in our own thin component layer (`lamzu-app/src/ui/`) so that an upgrade only touches one place.

### 14.1 Known issues / follow-ups (from the E3/E4 spikes)

- ~~**Tray menu theme:** the tray context menu is a light classic Win32 menu even in dark mode.~~ **Fixed:** `lamzud/src/win_dark_menu.rs` calls uxtheme `SetPreferredAppMode` (#135) + `FlushMenuThemes` (#136) on Windows 10 1903+ and re-applies them on theme change (muda's `MenuTheme` only covers menu bars).
- **No radio items:** muda has no radio menu items; use exclusive check items.
- ~~**Tray icon:** needs a light-taskbar variant.~~ **Fixed:** the glyph follows `SystemUsesLightTheme` and is swapped on theme change.
- **Title bar:** the native title bar follows the OS theme, not the app theme when the theme is pinned.
- ~~**Icons:** bundled Lucide icons are stroke 2; ship our own 1.5-stroke SVGs.~~ **Fixed (M5):** `lamzu-app/assets/icons/` holds our 1.5-stroke Lucide SVGs (ISC licence alongside); they also replace gpui-kit's icons by path, and any other kit icon is restroked to 1.5 when loaded.
- **Debounce control:** gpui-kit has no stepper; debounce uses a NumberInput with an "ms" suffix.
- ~~**Spike vs mockup:** DPI rows show numbers instead of radio dots, swatches are more saturated than the mockup, and 500 Hz is missing from the polling options.~~ **Fixed (M5):** radio dots, muted swatches from the mockup's LED tokens, polling options straight from the capability table (500–8000 Hz on the 8K dongle).
- **Linux (2026-12-12):** the first Linux type-check found two compile errors in `lamzud`'s non-Windows tray loop, now fixed; CI (`.github/workflows/ci.yml`) keeps the workspace compiling there. Off Windows, `lamzud` runs without a tray when it can't create one (no D-Bus session bus).
- **Rust version:** `lamzud` declares rust-version 1.92 (required by `tray-icon`) while the workspace says 1.89; align them.
- **Dependencies:** gpui-kit adds ~750 crates to Cargo.lock.

## 15. Milestones

1. **M0 — Core:**
   - workspace split
   - typed errors and a strict response check
   - transport trait with fixture tests
   - `DeviceState` snapshot
   - capability table
   - E1 and E2
   - **Done.**
2. **M1 — Setters:** every v1 setter, verified on the Maya X (E5). **Done 2026-12-12**; hardware findings in PROTOCOL.md.
   - The E3 and E4 spikes landed as `crates/lamzud` and `crates/lamzu-app` (fake data).
3. **M2 — Agent and IPC:** `lamzu-ipc`, then `lamzud` with tray (E3), then the CLI as a client with direct fallback. **Done 2026-12-12** (see §5.1).
4. **M3 — Stream Deck:** rewrite the plugin as a thin client. **Done 2026-12-12** (see §10.1); not yet tried on Stream Deck hardware.
5. **M4 — Design:**
   - pick a direction
   - tokens
   - high-fidelity mockups of three screens: connected, asleep/empty, DPI editing
   - gpui spike (E4)
6. **M5 — App:**
   - component layer and gallery
   - main screen
   - all §8 states
   - undo
   - keyboard
7. **M6 — Ship** (runs after M7, so the first release has screenshots and the guide). Decisions from 2026-12-12:
   - **Bundle.** One Windows installer containing `lamzud`, the app and the `lamzuctl` CLI, which always share a version. The Stream Deck plugin is a separate `.streamDeckPlugin` download on the release, not offered in the installer.
   - **Naming.**
     - Product: "lamzuctl", possibly renamed **OpenLamzu** (owner is considering it).
     - Windows file names are case-insensitive, so the app executable can't be `Lamzuctl.exe` next to `lamzuctl.exe`. With OpenLamzu: `OpenLamzu.exe` (app), `lamzud.exe` (agent), `lamzuctl.exe` (CLI).
     - Settle the name before the first release, and add a "not affiliated with Lamzu" disclaimer.
   - **Windows installer.**
     - Per-user, no admin: `%LOCALAPPDATA%\Programs\<product>\`. This is the path the Stream Deck plugin looks for.
     - Built with `cargo-packager` (NSIS). The same config later produces the .deb, AppImage and .dmg.
     - Install steps: Start Menu shortcut, HKCU Run autostart for `lamzud`, start `lamzud` after install, optional "Add CLI to PATH".
     - Upgrade and uninstall stop the agent through a new `agent.shutdown` IPC method. Uninstall removes the Run key and logs; user data is kept unless the user opts in.
     - A portable `.zip` alongside the installer.
     - **As built (2026-12-12):** `scripts/package.ps1` writes `dist\lamzuctl-<version>-setup.exe`, `-windows-x64.zip`, `lamzuctl-streamdeck-<version>.streamDeckPlugin` and `SHA256SUMS.txt`. cargo-packager (pinned 0.11.8) renders our own template, `packaging/windows/installer.nsi`, because its default one installs to `%LOCALAPPDATA%\<product>` (our log folder) and stops running apps by process name. Per user, no UAC, into `%LOCALAPPDATA%\Programs\lamzuctl`. Components: start at login (default on; an upgrade keeps it off if it was turned off) and add to the user PATH (default on). Before installing over an existing copy and before uninstalling, `packaging/windows/installer-helper.ps1` runs `lamzuctl agent stop` if a `lamzud.exe` from the install folder runs, then stops whatever still runs from that folder by process ID (the app first); processes are matched by full path, never by name. Uninstall removes files, the shortcut, the Run value, the PATH entry and the uninstall key, and keeps the logs (no opt-in yet). Unsigned.
   - **Signing.** Unsigned for the first beta; the README explains the SmartScreen warning. SignPath (OSS) or Microsoft Trusted Signing can come later.
   - **GitHub release.**
     - A GitHub Actions workflow on `v*` tags builds the Windows installer and zip and the Stream Deck plugin. **Done 2026-12-12:** `.github/workflows/release.yml` checks the tag against the workspace version, runs `scripts/package.ps1` and creates a **draft** release for the owner to publish. No Linux artifacts for now (owner decision): Linux users build from source with `packaging/linux/`.
     - CI on every push and pull request: `.github/workflows/ci.yml` (Windows: fmt, clippy, tests; Linux: clippy, tests).
     - SHA256 checksums and `actions/attest-build-provenance`.
     - Release notes come from `CHANGELOG.md`.
     - winget later.
8. **M7 — Review and docs** (owner request, 2026-12-12):
   - **Footprint audit** of lamzud, the app and the Stream Deck plugin. Measure CPU, memory, threads, wakeups and binary size in three situations: idle, window open, and mouse asleep. Then profile and trim. **Done 2026-12-12** (see `docs/FOOTPRINT.md`).
   - **README overhaul:** real screenshots of the app, tray and Stream Deck keys; install instructions, including the Linux udev rule; usage.
   - **"Adding a Lamzu mouse" guide**, for humans and AI agents. It covers:
     - capturing VID/PID and capabilities
     - the read-only probe
     - where the capability table lives
     - hardware-test rules: snapshot the profile first, write only to a spare profile, restore and diff afterwards
