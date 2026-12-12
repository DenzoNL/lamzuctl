# Adding a Lamzu mouse

This guide is for anyone, human or coding agent, who wants lamzuctl to support a Lamzu mouse
other than the one it was built on. Only one mouse has been tested on hardware so far: a
**Maya X with its 8K dongle (373E:001E)**. Every other model in the code is an educated
guess taken from the official web configurator's model table. This guide explains how to
turn that guess into tested support without damaging anyone's mouse.

Read [PROTOCOL.md](../PROTOCOL.md) §0 (index convention, evidence tags, safety) and §13
(blocklist) before you send anything to a device.

---

## 1. What "supported" means

A model moves up these levels one at a time. Each level needs evidence from real hardware.
Reading the source doesn't count.

| Level | Meaning | How you know |
|---|---|---|
| 0. Unknown | The VID is Lamzu's (0x373E or 0x37B0), but the VID/PID isn't in `KNOWN_DEVICES` | `lamzuctl list` shows `Status: Unknown (not in database, may still work)`. The app shows "Lamzu device (PID 0x…)" with the conservative capability set |
| 1. Detected | VID/PID is in `crates/lamzu-core/src/device_db.rs` with a model and capabilities | `lamzuctl list` shows the model name. The app and Stream Deck plugin show the model's options |
| 2. Reads work | Every read in `lamzuctl info` and the `dump` example returns plausible values with status 0xA1 | Output matches what the official web app shows for the same profile |
| 3. Setters verified | Every v1 setter was written, read back and restored on a spare profile (§5) | A diff of before and after `dump` output is empty |
| 4. Events verified | Push events (DPI button, link up/down, battery) arrive and decode | Output from the `listen` example |

When you report a level, say which connection you tested: wired, 1K dongle or 8K dongle.
These are different USB devices with different PIDs and polling-rate lists, so test each one
separately.

### Evidence tags

PROTOCOL.md tags every claim with one of these:

- **[HW]**: verified on real hardware. Name the model, the connection and the date.
- **[SRC]**: read from the official web app's source (Aurora / WEB HUB 1.0.40).
- **[INF]**: inferred. Say why.

When sources disagree, HW beats SRC, and SRC beats INF. Anything in this guide about models
other than the Maya X is **[SRC]** or **[INF]**.

### What happens to a mouse that's only partly supported

- **Unknown VID/PID:** `DeviceController::capabilities()` returns `None`. Setters then check
  only the generic ranges from `crates/lamzu-core/src/rules.rs`, not the model's limits. For
  example, `check_polling_rate` accepts any rate it can encode. The app falls back to
  `conservative()` in `crates/lamzu-app/src/model/caps.rs` (max 26000 DPI, 500/1000 Hz,
  1 and 2 mm LOD, sleep 60/300/600 s, no 20K FPS, angle tune or X/Y split).
- **Receivers shared by several models** (37B0:002E, 0036 and 0048) and the generic
  receivers (37B0:0001 and 0003) also have no single model (`KnownDevice::model()` is
  `None`), so they get the same treatment. The web app asks the receiver which mouse is
  paired with it (*Get paired VID/PID*, PROTOCOL.md §5.4). lamzu-core doesn't send that
  command yet.

---

## 2. Where per-model facts come from

The official configurator (LAMZU Aurora / WEB HUB, AppVer 1.0.40) loads its model table from
`https://www.lamzu.net/Config/env-models.json`. The file isn't vendored here. The capability
table in `device_db.rs` is our own re-expression of it ([SRC]). The fields map like this:

| `env-models.json` field | lamzu-core |
|---|---|
| `VIDWired` / `PIDWired` | `dev!(…, Wired, [MODEL])` |
| `PIDWireless`, `_1KDongle` | `dev!(…, Dongle1K, …)` |
| `PIDWireless4K8K`, `_8KDongle` | `dev!(…, Dongle8K, …)` (`VIDWireless4K8K` can differ from the wired VID: the Maya X V2's 8K dongle is 373E:0016, its wired PID is 37B0:001F) |
| `_4KDongle` | `dev!(…, Dongle4K, …)` (empty for every model in 1.0.40) |
| `_1KDongleIDVD` / `_8KDongleIDVD` | generic receivers 37B0:0003 / 37B0:0001 (no model) |
| `PollingRateWired` | `Capabilities::polling_wired` |
| `_1KDonglePollingRate`, `_4KDonglePollingRate`, `_8KDonglePollingRate` | `polling_1k_dongle`, `polling_4k_dongle`, `polling_8k_dongle` |
| `DPIMax` | `max_dpi` |
| `DPIMaxStageNum` | `max_dpi_stages` (5 for every model) |
| `LOD` | `lod_mm` |
| `SleepTimeGrade` | `sleep_times_s` (converted to seconds) |
| `_20KFPS` | `extreme_20k_fps` |
| `AngleTuneEnable` | `angle_tune` |
| `DPIXYEnable` | `xy_split` |
| `DynamicSensivtyEnable` (sic) | `adaptive_dpi` (informational) |
| `GlassModeEnable` | `glass_mode` (informational) |
| VID 0x3554 (`IsCompx`) | `protocol: Protocol::Compx`. The app picks the protocol by VID only and never reads `IsCompx` (PROTOCOL.md §1.2) |
| `IsNewProtocol` | not stored. It's 1 for every model, and only the new protocol is implemented |
| `IsSensorModelCmd` | not stored. When it's 1, the app reads the sensor model (PROTOCOL.md §5.5), which can change max DPI, DPI step and LOD options |
| `DeviceBLPID`, `Receiver*BLPID` | **bootloader PIDs: never open these** (§5.6) |
| `HyperModeEnable`, `bhopWheelEnable`, `SensorOffsetEnable`, `CombineKeyEnable`, `DPIIndicatorEnable`, `LightEnablePID` | no field yet |
| profile count | not in the model table. 3 comes from the app source ([SRC]) and is confirmed on the Maya X ([HW]) |

The model table describes what the official app *shows*. It isn't proof of what the
firmware accepts. Treat every value as [SRC] until you've tested it.

---

## 3. Find your device

All commands below run from the repository root in PowerShell on Windows. They're all
read-only.

### 3.1 VID/PID and interfaces

```powershell
# One entry per physical device (its command interface), with the model name if known.
cargo run -p lamzuctl -- list

# Every HID interface of every Lamzu device: VID:PID, interface number,
# usage page:usage, role (commands/events) and path. Opens nothing.
cargo run -p lamzu-core --example interfaces
```

`lamzuctl list` only enumerates devices and never opens one, even when the agent is running.
Plug in the cable and each receiver one at a time, and write down every VID:PID you see.
Each one is a separate USB device.

On the Maya X 8K dongle the layout is ([HW], PROTOCOL.md §1.1):

| Interface | Usage page:usage | Role |
|---|---|---|
| MI_02 | **FFFF:0000** | commands: 64-byte feature report, report ID 0 |
| MI_01, one collection | **FFA0:0001** | push events: input report ID 4, 8 data bytes |
| MI_01, other collections | 000C:0001, 0001:0080, 0001:0006, FFFF:0001 | consumer keys, system control, keyboard, unused vendor |
| MI_00 | 0001:0002 | the mouse itself (owned by the OS) |

lamzu-core chooses the command interface by usage `COMMAND_USAGE` (FFFF:0000) and the event
interface by `EVENT_USAGE` (FFA0:0001), both in `crates/lamzu-core/src/device.rs`.
On Windows every MI_01 collection reports interface 1, so lamzu-core selects by usage page.
On Linux it falls back to interface 2 for commands and interface 1 for events. If your
model's layout differs, record it in the issue: interfaces are where a new model is most
likely to break.

### 3.2 Read-only device info

```powershell
cargo run -p lamzuctl -- info               # active profile, polling, DPI, firmware, battery, sensor
cargo run -p lamzuctl -- profiles           # every profile
cargo run -p lamzuctl -- get firmware       # mouse and dongle firmware
cargo run -p lamzuctl -- --device 2 info    # pick a device: index from `list`, PID ("001e") or name substring
cargo run -p lamzuctl -- --direct info      # bypass the running agent and open the device directly
```

`info`, `profiles` and every `get` command only read. Without `--direct` they go through the
`lamzud` agent if it's running, and the agent only serves the one device it picked.
Use `--direct` together with `--device` to read a particular one.

To see the status byte of every command, set `LAMZU_TRACE=1`:

```powershell
$env:LAMZU_TRACE=1; cargo run -p lamzuctl -- --direct info; Remove-Item Env:LAMZU_TRACE
```

Each command prints a line like this:

```
lamzu-trace dev=02 cat=01 op=80 sends=1 reads=1 status=[A1] -> ready
```

On a compatible mouse every read is `A1` on the first read. Persistent `A0` means asleep
(§5.7). A status above `A1`, or echoes in brackets such as `A1(01/80)`, means it's a reply
to a different command. Report all of these.

### 3.3 Snapshot a profile: the `dump` example

```powershell
cargo run -p lamzu-core --example dump -- <profile> [<device>]
cargo run -p lamzu-core --example dump -- 3 001e > before-p3.txt
```

`dump` sends only read commands. `read_raw` refuses anything else. It prints one line per
setting with the raw reply bytes from the status byte on, then a decoded `summary` line.
The profile must be 1–3 (`rules::check_profile`). Without a device selector, when several
devices are connected, it sends one *get profile* to each to find the one that answers.

The raw lines have the same format as the golden fixtures in
`crates/lamzu-core/src/controller/tests.rs` (`CAPTURES`), so you can paste them in as
fixtures.

### 3.4 Push events: the `listen` example

```powershell
cargo run -p lamzu-core --example listen [-- <device>]
```

`listen` opens only the FFA0:0001 interface and reads from it. It never sends anything.
It prints a checklist: press the DPI button, switch profile with a button combo if the mouse
has one, plug and unplug the cable, and let the mouse sleep and wake. Each report comes out
as raw hex plus the decoded `DeviceEvent` from `crates/lamzu-core/src/events.rs`. If there's
no event interface, it lists every interface instead. Stop it with Ctrl+C.

---

## 4. What to add in code

### 4.1 The device_db entry

All the per-model data is in `crates/lamzu-core/src/device_db.rs`.

1. **Pick or create a capability preset.** Existing presets: `GEN1` (first generation,
   1 kHz wired), `GEN1_20K`, `H20` (54H20, 8 kHz wired), `H20_50K` and `LM20`. To vary one
   field, use struct update syntax:

   ```rust
   model!(NEW_MOUSE, "New Mouse", Capabilities { max_dpi: 26000, ..GEN1 });
   ```

2. **Add the model to `MODELS`.** The `every_model_has_a_device` test fails if a model has no
   device.
3. **Add one `dev!` line per USB device:** wired, each dongle. Put dongles that several models
   share in one entry that lists all of them.
4. **Add a test** in the `tests` module that looks up each new VID/PID and checks the
   connection and `polling_rates(connection)`, like `owner_maya_x_8k`. `unique_ids` catches
   duplicate VID/PIDs. When two models claim the same PID, keep one and comment why, as the
   file does for 37B0:0013.

`Capabilities` fields:

| Field | Type | Meaning | Used by |
|---|---|---|---|
| `protocol` | `Protocol` | `Aurora` (64-byte feature reports, every 0x373E/0x37B0 model) or `Compx` (Atlantis 0x3554, unsupported) | informational |
| `max_dpi` | `u16` | highest DPI | `rules::max_dpi`, DPI setters, app DPI editor |
| `max_dpi_stages` | `u8` | stage limit | app "Add stage". The core checks the global `rules::MAX_DPI_STAGES` (5) |
| `profiles` | `u8` | onboard profiles | app profile bar. The core checks the global `DEFAULT_PROFILE_COUNT` (3, `types.rs`) |
| `polling_wired`, `polling_1k_dongle`, `polling_4k_dongle`, `polling_8k_dongle` | `&[u16]` | Hz per connection | `rules::check_polling_rate`, app, Stream Deck |
| `lod_mm` | `&[f32]` | lift-off options | `rules::check_lod`, app |
| `sleep_times_s` | `&[u16]` | sleep options in seconds | `rules::check_sleep_time`, app |
| `extreme_20k_fps` | `bool` | 20K FPS shown | app (hidden when false) |
| `angle_tune` | `bool` | angle tune | setter refuses when false, app hides it |
| `xy_split` | `bool` | separate X/Y DPI | setter refuses when false, app hides it |
| `adaptive_dpi`, `glass_mode` | `bool` | LM20 extras | informational, not implemented |

Global limits that aren't per model yet: profile count 3 (`types::DEFAULT_PROFILE_COUNT`),
5 DPI stages (`rules::MAX_DPI_STAGES`), DPI step 50 (`rules::DPI_STEP`), minimum DPI 50,
debounce 0–15 ms, and angle tune −30..+30. If your mouse differs on any of these, for
example a PAW3955 sensor with a DPI step of 1 (PROTOCOL.md §5.5), the limit has to move into
`Capabilities` first. That's a code change with tests, not a table edit.

### 4.2 Model-specific quirks

There are none in the code today. Every model goes through the same paths. If you find one,
put it here:

| Kind of difference | Where |
|---|---|
| A capability (present/absent, range, option list) | a `Capabilities` field and preset in `device_db.rs`. If clients need it, also `lamzu_ipc::Capabilities` and `Capabilities::from_core` in `crates/lamzu-ipc/src/messages.rs` (new fields with `#[serde(default)]` so older clients still parse) |
| A different byte layout or offset | `crates/lamzu-core/src/protocol.rs` (`LAYOUT`, the `DATA_*` constants, `build_command`). If only some models differ, add a capability flag and branch on it in `controller.rs` / `controller/setters.rs` |
| Timing (reply delay, settle after write, re-link window) | `protocol.rs` (`response_delay`, `settle_delay`), `crates/lamzu-core/src/settle.rs` (`PROFILE_SWITCH_SETTLE`, `LINK_UP_SETTLE`) |
| Push-event layout | `crates/lamzu-core/src/events.rs` (`DeviceEvent::parse`). For example, the web app reads `04 A5 01 01` as a disconnect on the Orcus V2 only (PROTOCOL.md §4) |
| A new allowed write | `ALLOWED_WRITES` in `protocol.rs`. Never add anything from §13 |
| Interface selection | `select_command_interfaces` / `select_event_interface` in `device.rs` |

### 4.3 Tests and the fake device

- **Fixture tests** (`crates/lamzu-core/src/controller/tests.rs`): `MockTransport` answers
  from a table keyed by (target, category, opcode, first param). Real captures from
  `dump` go into a `CAPTURES`-style table for your model, with golden tests asserting the
  decoded values. Set the USB IDs with
  `DeviceController::with_transport(mock).without_delays().with_usb_ids(vid, pid)` so
  capability checks use your model. `wired_maya_x_offers_125_hz_but_not_8k` in
  `controller/tests/setters.rs` is an example.
- **Setter tests** (`controller/tests/setters.rs`): one test per write layout you verified,
  asserting the exact bytes sent (`sent_writes()`).
- **The fake mouse** (`crates/lamzu-core/src/fake.rs`, feature `fake-device`): `FakeMouse`
  is a Maya X on its 8K dongle and reports `FAKE_USB_IDS` = 373E:001E. `lamzud --mock` and
  the app, agent and Stream Deck tests all use it. Inside lamzu-core you can build a
  controller over it with other USB IDs (`DeviceController::with_transport(fake.clone())
  .with_usb_ids(vid, pid)`). To serve another model from `lamzud --mock`, the fake first
  needs a constructor that takes USB IDs (and model-specific register defaults), and
  `FakeBackend::open` in `crates/lamzud/src/backend.rs` has to use them. That doesn't
  exist yet.

### 4.4 How the agent, app and plugin pick up capabilities

You don't need to change anything in the clients for a plain device_db entry:

- `lamzud` builds each `devices.list` entry with `device_info()` in
  `crates/lamzud/src/backend.rs`: `lookup_device` → `model()` →
  `lamzu_ipc::Capabilities::from_core(&caps, connection)`, which flattens the polling list
  for that connection.
- The app (`crates/lamzu-app/src/model/caps.rs`, `effective()`) uses the agent's
  capabilities, then its own `lookup_device`, then `conservative()` (and marks the model
  unknown).
- The Stream Deck plugin uses the profile count and stage list from the agent's
  `DeviceState`, falling back to `DEFAULT_PROFILE_COUNT`.
- The CLI's setters go through `DeviceController`, which calls `capabilities()` and
  `connection()` from the device_db.

---

## 5. Safe verification on hardware

**Every setter writes to the mouse's flash immediately.** There's no save step and no undo
on the device (PROTOCOL.md §0.3). Follow this order and don't skip steps.

### 5.1 Ground rules

1. **Reads first.** Get to level 2 (§1) before you write anything.
2. **Only write to a spare profile.** Ask the owner which profile they don't use. On the
   Maya X tests that was profile 3. Never write to a profile the owner uses without asking
   first, and never write to the active profile while they're using the mouse.
3. **Snapshot, write, read back, restore, diff.** If you can't restore a setting, don't
   write it.
4. **One setting at a time.** Stop at the first surprise.
5. **Don't send anything on the blocklist** (§5.5), not even "to see what happens".
6. **If you're a coding agent, a human must approve each write session.** Don't write to a
   real mouse on your own initiative.

### 5.2 Procedure

```powershell
# 0. Which profile is active? It must not be the spare one (3 here). We write profile 3
#    without switching to it.
cargo run -p lamzuctl -- get profile

# 1. Snapshot the spare profile.
cargo run -p lamzu-core --example dump -- 3 > before-p3.txt

# 2. Write one setting to profile 3 only. `set` reads the value back and prints it.
#    --profile writes that profile without making it active.
cargo run -p lamzuctl -- set --profile 3 debounce 4

# 3. Read back independently.
cargo run -p lamzu-core --example dump -- 3 > during-p3.txt

# 4. Restore the original value (from the summary line of before-p3.txt).
cargo run -p lamzuctl -- set --profile 3 debounce 2

# 5. Snapshot again and compare. No output means identical. (Compare-Object copes with
#    the UTF-16 files that `>` writes in Windows PowerShell 5.1; git diff does not.)
cargo run -p lamzu-core --example dump -- 3 > after-p3.txt
Compare-Object (Get-Content before-p3.txt) (Get-Content after-p3.txt)
```

Setters available through `lamzuctl set --profile N`: `dpi-stages`, `dpi-count`,
`dpi-value`, `dpi-color`, `polling-rate`, `lod`, `debounce`, `motion-sync`, `angle-snap`,
`angle-tune`, `ripple`, `performance-mode`, `20k-fps`, `sleep`, `xy-split`. `dpi`
(the active stage) also takes `--profile`. `set profile <ID>` switches the active profile and
takes no `--profile`. Run `cargo run -p lamzuctl -- set --help` for the arguments.

Settings that are hard to restore:

- **DPI table.** Shrinking the stage count zeroes the hidden slots on the device ([HW]).
  Restore with the full original list: `set --profile 3 dpi-stages 400,800,1600,3200,6400`.
- **X/Y split.** Turning it off rewrites every stage with Y = X. Restore by turning it on and
  setting `dpi-stages` with `XxY` values.
- **Performance mode.** Switching to High-Speed also turns 20K FPS off. Restore the mode
  first, then 20K FPS.
- **Active profile.** `set profile` re-links the radio. Commands answer 0xA0 for up to about
  1 s, then `04 06 01` and `04 A5` arrive (PROTOCOL.md §3.3). lamzu-core rides this out for
  2.5 s. Switch back to the owner's original profile when you're done.
- **Sleep time.** Stored per profile ([HW]), but it's unknown whether a non-active profile's
  value takes effect.

Run `listen` in a second terminal while you write. On the Maya X, writes to an inactive
profile produced no events ([HW]). Whether writes to the active profile do is untested.

### 5.3 Through the agent or directly

`lamzuctl set` goes through `lamzud` when it's running. That's fine, and it's how the app
and Stream Deck write too. To bypass the agent, use `--direct`. The cross-process lock
(`crates/lamzu-core/src/lock.rs`) stops the agent and the CLI from interleaving
transactions. The `dump` and `listen` examples always open the device directly.

### 5.4 Testing without hardware

For anything that isn't specifically about the new mouse, use the simulated Maya X on a
private pipe. It can't touch a real device or the owner's agent:

```powershell
$env:LAMZU_IPC_ENDPOINT = "lamzu-test-$PID"   # becomes \\.\pipe\lamzu-test-<pid>
cargo run -p lamzud -- --mock --verbose        # fake-device is a default feature of lamzud
# in another terminal, with the same LAMZU_IPC_ENDPOINT:
$env:LAMZUCTL_AGENT_ONLY = 1                   # never fall back to direct HID access
cargo run -p lamzuctl -- info
```

`LAMZU_MOCK_*` variables add scenarios: `LAMZU_MOCK_WRITE_DELAY_MS`,
`LAMZU_MOCK_REJECT_WRITES=1`, `LAMZU_MOCK_ABSENT=1`, `LAMZU_MOCK_SLEEP_AFTER_S` and
`LAMZU_MOCK_QUIET=1` (see `crates/lamzud/src/main.rs`).

### 5.5 What the mouse must never receive

`check_command_allowed` in `protocol.rs` refuses all of the following before anything
reaches the device. Don't work around it, and don't add any of these to `ALLOWED_WRITES`:

| Cat | Op | Effect |
|---|---|---|
| 0x00 | 0x00 | system sub-command: `[7]=0xB0` enters the **bootloader**, `[7]=0xC0` is a **factory reset** |
| 0x00 | 0x0D | **profile reset** (same opcode as X/Y split in category 0x01) |
| 0x00 | 0x10 | **rewrites the receiver's USB VID/PID** |
| 0xB0 | any | bootloader and flash erase/program |

Any write (opcode bit 7 clear) that isn't in `ALLOWED_WRITES` is also refused. Button
remapping (cat 0x03) and macros (cat 0x04) aren't implemented. They can leave a mouse with no
left click (PROTOCOL.md §13).

### 5.6 Bootloader PIDs

lamzu-core never lists or opens a bootloader-mode device (`is_bootloader` in `device.rs`). It
skips any PID matching 0xB0xx, which covers the Maya X (373E:B01C mouse, B01E 8K dongle, B01D
1K dongle), plus an explicit list of 0x37B0 bootloader PIDs from `env-models.json` that don't
match that pattern:

- TACHI 0006, INCA 000A, Maya 0012, PARO 0008, THORN 0018, THORN V2 (54H20) 0041 and
  ORCUS 0043.
- Receivers 0002, 0004, 002F, 0033 and 0037.

**The LM20 models can't be filtered this way:** their listed bootloader PID is the same as the
normal PID (for example, Maya X LM20 0044, LM20 receiver 0048). If a device re-enumerates after
a command, or behaves differently from its normal mode, **stop and send nothing**, and recover
with the official updater. When you add a model, add any bootloader PID that doesn't match
0xB0xx to `BOOTLOADER_37B0` (or a new list for its VID) in the same change.

### 5.7 If the mouse stops answering

- **Persistent status 0xA0** on target-2 commands (mouse), with correct echoes and a zero
  payload, while the dongle (targets 0 and 1) still answers 0xA1: **the mouse is asleep or
  out of range.** lamzuctl prints "mouse is not responding (asleep, powered off, or out of
  range)" and exits with code 2;
  `lamzuctl get status` checks this. **Wake it by moving or clicking it.** No wake command
  exists. Queries don't wake it ([HW], SPEC E2).
- **Right after a profile switch or a link-up,** 0xA0 for up to about 1 s is normal re-linking,
  not sleep. Wait 2.5 s.
- **Wired and dongle both connected:** the mouse answers only on the active one. Pick the
  other one with `--device`.
- **"device kept returning stale responses"** (replies to the wrong command): another program is
  using the device, such as the web app in a browser tab or a second tool. Close it.
- **Still nothing:** unplug and replug the receiver or cable. Don't send anything else, and
  never anything from §5.5.

---

## 6. Recording findings

### 6.1 In PROTOCOL.md

- Add hardware results to the matching command section with a **[HW]** tag, the model,
  the connection and the date. Follow §2.3 "Hardware result (Maya X + 8K dongle, 2026-12-12)".
- If hardware contradicts [SRC] text, keep both and mark the **Conflict:** inline, then say
  which one wins (HW).
- Tick or add items in the §15 checklist. Questions for a model that's still unverified,
  such as profile count, stage count, sensor model, dongle firmware tail and the
  `04 02` payload, are worth answering for every model.
- Add raw captures as hex with hidapi indices (report ID at `[0]`).
- Add model-specific behaviour as a short subsection or table row naming the model. Don't
  change the Maya X text unless it was wrong.

### 6.2 Report template

Use this for an issue (`.github/ISSUE_TEMPLATE/new-mouse.md` has the same content) or a PR
description:

```markdown
### Mouse
- Model (as sold):
- Connection(s) tested: wired / 1K dongle / 8K dongle
- VID:PID per connection (from `lamzuctl list`):
- Firmware (`lamzuctl get firmware`): mouse … / dongle …
- OS:
- lamzuctl commit:

### Interfaces
Output of `cargo run -p lamzu-core --example interfaces` (paths may be trimmed):

### Read-only results (level 2)
- `lamzuctl --direct info` output:
- `LAMZU_TRACE=1` lines with anything other than `status=[A1] -> ready`:
- `dump` of one profile (raw lines + summary):
- Do the values match the official web app for the same profile? yes / no (which differ):

### Events (level 4)
`listen` output for: DPI button, cable plug/unplug, sleep/wake, profile button (if any):

### Writes (level 3), only on a spare profile
- Profile used:
- Settings written, read back, restored:
- Before/after `dump` of the profile identical? yes / no:
- Anything unexpected (status bytes, echoes, events, re-links):

### Not tested / open questions
```

A PR that adds a model should contain:

- the device_db entries and tests
- fixtures from real captures, if you have them
- the PROTOCOL.md additions with evidence tags
- a summary of which level each connection reached

`cargo test --workspace --all-features` must pass.

---

## 7. Other Lamzu models

Every model below except the Atlantis uses the same 64-byte feature-report command set in
the official app: one class (`sm`), chosen by VID ([SRC], PROTOCOL.md §1.2). Whether the
firmware really behaves the same is **[INF]** for everything except the Maya X on its 8K
dongle. IDs are hex, VID 0x37B0 unless noted, and agree with `device_db.rs`.

| Model | Wired | Receivers | Preset | Differences vs Maya X (from `env-models.json`) | Likely compatibility |
|---|---|---|---|---|---|
| **Maya X** | 373E:001C | 1K 373E:001D, 8K 373E:001E | `GEN1` | — | **[HW] via the 8K dongle.** Wired and 1K dongle: [INF] high |
| Maya X V2 | 001F | 8K 373E:0016 | `GEN1` | none in the table | [INF] high |
| TACHI | 0005 | 1K 000B, 8K 000C | `GEN1` | older firmware line (0.0.0.15), non-0xB0xx bootloader PID 0006 | [INF] high |
| INCA | 0009 | 1K 000F, 8K 0010 | `GEN1` | bootloader PID 000A | [INF] high |
| Maya | 0011 | 1K 0013, 8K 0015 | `GEN1` | bootloader PID 0012. 0013 is also listed as Tachi Lite's generic 8K ID | [INF] high |
| PARO | 0007 | 1K 000D, 8K 000E | `GEN1` | bootloader PID 0008 | [INF] high |
| THORN | 0017 | 1K 0019, 8K 001B | `GEN1` | bootloader PID 0018 | [INF] high |
| THORN V2 | 0021 | 8K 0023 (1K: generic 0003) | `GEN1` | — | [INF] high |
| Tachi Lite | 001C | 8K 001E | `GEN1` | same PID numbers as the Maya X under the other VID | [INF] high |
| Atlantis OG Champion | 0025 | 8K 0027 | `GEN1_20K` | 20K FPS flag | [INF] high |
| Atlantis Mini | 0028 | 1K 002B, 8K 002A | `GEN1_20K` | 20K FPS flag | [INF] high |
| Maya M (54H20) | 002C | 8K 002E (shared) | `H20` | different MCU generation, 8 kHz wired, scroll bhop | [INF] medium |
| THORN V2 (54H20) | 0030, 0040 | 8K 0032, 002E (shared) | `H20_50K` | 50000 DPI, 1–25 min sleep set, bootloader 0041 | [INF] medium |
| DM198 (54H20) | 0034 | 8K 0036 (shared) | `H20` | 8 kHz wired | [INF] medium |
| DM198 OP (54H20) | 0038 | 8K 0036 (shared) | `H20` | 8 kHz wired | [INF] medium |
| Maya X (54H20) | 003A | 8K 003B | `H20` | 8 kHz wired | [INF] medium |
| Maya (54H20) | 003C | 8K 0036 (shared) | `H20` | 8 kHz wired, scroll bhop | [INF] medium |
| Atlantis Mini (54H20) | 003E | 8K 003F | `H20` (no X/Y split) | table says `IsCompx=1`, `IsSensorModelCmd=0`. The app ignores `IsCompx` and uses the 64-byte protocol for VID 0x37B0 | [INF] low–medium: verify reads carefully |
| ORCUS | 0042 | 8K 0036 (shared) | `H20_50K` | 50000 DPI, long sleep set, bootloader 0043 | [INF] medium |
| Maya X (LM20) | 0044 | 8K 0048 (shared) | `LM20` | glass mode, adaptive DPI, sensor offset (not implemented), 50000 DPI, long sleep set. Bootloader PID equals the normal PID | [INF] medium–low |
| Maya M (LM20) | 0052 | 8K 0048 (shared) | `LM20` | as above | [INF] medium–low |
| Maya (LM20) | 0050 | 8K 0048 (shared) | `LM20` | as above | [INF] medium–low |
| Mini (LM20) | 0046 | 8K 0054 | `LM20` | as above | [INF] medium–low |
| Orcus V2 (LM20) | 0056 | 8K 0048 (shared) | `LM20` (no glass mode) | `04 A5` event means disconnect on this model | [INF] medium–low |
| LX11 (LM20) | 0058 | 8K 0048 (shared) | `LM20` | as Maya X (LM20) | [INF] medium–low |
| Inca V2 (LM20) | 005A | 8K 0048 (shared) | `LM20` | as Maya X (LM20) | [INF] medium–low |
| Atlantis (original) | 3554:F50F | 1K 3554:F50D, 8K 3554:F510 | `Compx` | different 16-byte protocol (PROTOCOL.md §14) | **not compatible**, unsupported |

Generic receivers 37B0:0001 (8K) and 37B0:0003 (1K) can belong to any first-generation model.

How the ratings were judged ([INF]):

- **High:** same generation as the Maya X: same capability values, same firmware naming
  (`*_Mouse_840_APP_*`) and `IsSensorModelCmd=1`.
- **Medium:** the 54H20 models are a newer platform with 8 kHz wired polling. The app drives
  them with the same code, but no capture exists.
- **Medium–low:** the LM20 models add features lamzuctl doesn't implement, their bootloader
  PID equals the normal PID, and the 0x48 receiver has LEDs.
- On every model behind a shared receiver, lamzuctl can't tell which mouse it is until the
  paired VID/PID query (§1) is implemented.
