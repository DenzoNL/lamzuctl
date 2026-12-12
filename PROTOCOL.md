# Lamzu Mouse HID Protocol

Unofficial, reverse-engineered description of the HID protocol spoken by Lamzu mice
(VID 0x373E / 0x37B0) and their wireless receivers, written for `lamzuctl`.

Basis: the official LAMZU "Aurora / WEB HUB" web app, **AppVer 1.0.40** (`env-models.json`),
plus hardware captures from the owner's **Maya X 8K** (wired PID 0x001C, 8K dongle 373E:001E).

---

## 0. Overview and safety

### 0.1 Index convention (read this first)

**Every byte offset in this document is a hidapi buffer index: report ID at `[0]`, for both
requests and responses.** A request is a 65-byte buffer passed to `send_feature_report`
(`buf[0] = 0x00`); a response is the 65-byte buffer filled by `get_feature_report` with
`buf[0] = 0x00` on entry.

How this maps to the web app source (the main past source of errors):

| Direction | Web app JS index | hidapi index (this doc) |
|---|---|---|
| Request (`sendFeatureReport(0, t)`, `t` has no report ID) | `t[i]` | `buf[i+1]` |
| Response (`receiveFeatureReport(0)`, `hidIndex = 0`) | `r[i]` | `buf[i]` (no shift) |
| Response with `hidIndex = 1` (browser stripped the report ID) | `r[i]` | `buf[i+1]` |

`hidIndex` is a browser framing artefact, not a firmware variant. hidapi always returns the
report ID at `[0]`, so with hidapi there is never any shift to detect. A field therefore sits at
the **same index in a request and in its response**.

Input reports (push events, section 4) use the same convention: `[0] = 0x04` (report ID).

### 0.2 Confidence tags

- **[HW]**: verified on real hardware (Maya X 8K captures, or Windows HID descriptor read via
  `HidP_GetCaps`, which sends nothing to the device).
- **[SRC]**: read from web app 1.0.40 source. Pointers name the minified function, e.g.
  `sm.getPollingRate` (`index.js`, class `sm`) or `H0` (`index-CG8bcIP7.js`, settings loader).
- **[INF]**: inferred. Reasoning given where it matters.

Precedence when sources disagree: **HW > SRC > INF**. Disagreements are called out inline
with **Conflict:**.

### 0.3 Safety

**Improper use of these commands can brick a device or wipe its configuration.**

- This is unofficial, reverse-engineered documentation. Only a handful of reads are
  hardware-verified (see section 15).
- **Every setter persists immediately to flash.** There is no separate save/commit command.
  Do not write on every slider tick; write on release, as the official app does.
- Never send anything in the blocklist (section 13): bootloader entry, factory reset,
  USB VID/PID rewrite, flash erase/program.
- Read before you write; test one command at a time; start with reads (opcode bit 7 set).
- The authors take no responsibility for damage to your hardware.

---

## 1. Transport

### 1.1 Interfaces [HW]

Read from the Windows HID descriptors of the Maya X 8K dongle 373E:001E:

| Windows path suffix | UsagePage:Usage | Reports | Role |
|---|---|---|---|
| `MI_00` | 0001:0002 | input, no report ID, 8 B | normal mouse data (OS-owned) |
| `MI_01&COL01` | 000C:0001 | input 2 B | consumer keys |
| `MI_01&COL02` | 0001:0080 | input 1 B | system control |
| `MI_01&COL03` | 0001:0006 | in 8 B / out 1 B | keyboard (macros) |
| **`MI_01&COL04`** | **FFA0:0001** | **input, report ID 4, 8 data bytes** | **push events** |
| `MI_01&COL05` | FFFF:0001 | input, report ID 5, 8 data bytes | unknown, unused by the app |
| **`MI_02`** | **FFFF:0000** | **feature, no report IDs (ID 0), 64 data bytes** | **commands** |

The 64-byte feature report and the ID-4 input report are on different interfaces, so two
handles are needed. [HW + INF]

### 1.2 Discovery

- Command handle: open `usage_page == 0xFFFF && usage == 0x0000`. [HW]
- Event handle: open `usage_page == 0xFFA0 && usage == 0x0001`. [HW]
- On Windows all MI_01 collections report `interface_number == 1`; select by usage page, not
  interface number. On Linux/hidraw the MI_01 node delivers all report IDs interleaved;
  filter on `buf[0] == 0x04`. [INF]
- The web app filters by VID only (0x373E, 0x37B0), no usage page, and picks the handle whose
  feature report has `reportCount == 64` for commands and the one with input report ID 4 for
  events (`sm.findReadFileDeviceAndSetReportDevice`). [SRC]
- VID **0x3554** (Atlantis) uses a different protocol (section 14). The app switches class on
  VID only (`f==13652 ? Tie : sm`); the `IsCompx` model flag is never read. [SRC]
- **Exclude bootloader PIDs**: Maya X mouse BL 373E:B01C, 8K dongle BL 373E:B01E (and every
  `*BLPID` in `env-models.json`). A VID-only filter would list them. [SRC]

### 1.3 Wired vs dongle, identifying the mouse

- Every connected VID/PID is a separate device; the app never auto-picks wired vs wireless. [SRC]
- Maya X identities [SRC, env-models]: wired 373E:001C, wireless 4K/8K dongle 373E:001E,
  generic 8K "IDVD" dongle 37B0:0001. The 8K dongle enumerates as 373E:001E on the owner's
  machine. [HW]
- Several models share dongle PIDs, so after opening a dongle the app asks it which mouse is
  paired with *Get paired VID/PID* (section 5.4). It remaps a reported 37B0:001C to 373E:001C. [SRC]

---

## 2. Framing

### 2.1 Packet layout [SRC + HW]

| idx | Request | Response |
|---|---|---|
| 0 | `0x00` report ID | `0x00` report ID |
| 1 | `0x00` | **status** (section 2.3) |
| 2 | `0x00` | unknown, never read by the app |
| 3 | **target**: `0x02` mouse, `0x00` receiver (MCU1), `0x01` receiver secondary (see below) | echo |
| 4 | **length** (section 2.2) | echo |
| 5 | **category** | echo |
| 6 | **opcode** (bit 7 set = get) | opcode echo |
| 7.. | params; per-profile commands put the **1-based profile** at `[7]` | data; per-profile replies echo the profile at `[7]`, value from `[8]` |

Unused bytes are `0x00`. No checksum, no sequence number, no CRC. [SRC]

Target `0x01`: used for *Get paired VID/PID*, *Get USB PID*, and as `LightDeviceID` for
receiver lighting. Audit 1 calls it the dongle's "USB identity / link" endpoint; audit 3 calls it
a second receiver MCU (the updater reads firmware version from targets 0 and 1 on two-MCU
receivers). Both roles are consistent with the code; the exact nature is [INF].

Categories:

| Cat | Area |
|---|---|
| 0x00 | general / system (fw version, battery, profile, sleep, debounce, system sub-commands) |
| 0x01 | sensor / performance (polling, DPI, LOD, toggles) |
| 0x02 | lighting, DPI colours, DPI indicator |
| 0x03 | buttons |
| 0x04 | macros |
| 0xB0 | **bootloader** (dangerous) |

Opcodes collide across categories (e.g. 0x88 is debounce in cat 0 and LOD in cat 1). **Always
key on (category, opcode)** and check both echoes. Collisions:

| Op | Meanings by category |
|---|---|
| 0x00 | cat 0 **system sub-command (factory reset / enter BL)** · cat 1 set polling · cat 2 set light effect · cat 3 set button |
| 0x01 | cat 1 set DPI table · cat 2 set DPI colours · cat 3 set button-combine · cat 4 allocate macro · cat B0 erase |
| 0x02 | cat 1 set active stage · cat 2 set brightness · cat 4 delete macro · cat B0 program |
| 0x04 | cat 1 set angle snap · cat 2 set DPI indicator · cat B0 exit BL |
| 0x08 / 0x88 | cat 0 debounce · cat 1 LOD |
| 0x0D | cat 0 **reset profile** · cat 1 set X/Y split |
| 0x1A / 0x9A | cat 0 fast actuation · cat 1 adaptive DPI |
| 0x80 | cat 1 get polling · cat 2 get light effect · cat 3 get button · cat B0 get BL version |
| 0x81 | cat 0 fw version · cat 1 DPI table · cat 2 DPI colours · cat 3 button-combine · cat 4 macro size |
| 0x82 | cat 0 EID · cat 1 active stage · cat 2 brightness |
| 0x83 | cat 0 battery · cat 4 macro data · cat B0 verify |
| 0x84 | cat 1 angle snap · cat 2 DPI indicator |
| 0x8B | target 2 cat 1 performance mode · target 1 cat 0 paired VID/PID |

### 2.2 Length byte `[4]` [SRC]

Number of bytes from `[7]` onward. For reads it is the expected **reply** data size, not the
request parameter count (fw version 16, battery 2, DPI colours 19). Values are copied from the
app, not computed; use them verbatim. Firmware does not appear to enforce it: the DPI-stage
read sends 0x0A and still gets the full table back [HW].

### 2.3 Status byte `[1]` and retry [SRC]

Logic of `sm.retrySetGet` (`commonDelay` = 15 ms):

```
send; sleep 15 ms; read
if status == 0xA1 (or 0x02): done
repeat up to 5 times:
  if status > 0xA1:   sleep; RESEND; sleep; read; if 0xA1 -> done
  if status < 0xA1:   up to 30x { sleep; READ AGAIN (no resend); if 0xA1 -> done }
                      then sleep; RESEND; sleep; read; if 0xA1 -> done
give up (the app returns the last buffer anyway)
```

| Status | Meaning |
|---|---|
| **0xA1** | done, data valid. The only success value for normal commands. [SRC] |
| 0x02 | accepted as done; seen in bootloader replies. [SRC/INF] |
| < 0xA1 (0xA0, 0x00, …) | not ready / busy: re-read the feature report **without** resending. [SRC logic, meaning INF] |
| > 0xA1 (0xA2, 0xA3, …) | rejected / error: resend. Individual values are not distinguished. [SRC logic, meaning INF] |

**Hardware result (Maya X + 8K dongle, 2026-12-12) [HW]:**
- With the mouse awake, all 23 read commands returned **0xA1 on the first read** after 15 ms.
  No 0xA2 or 0xA3 was ever seen.
- With the mouse asleep, target-2 commands return **0xA0 on every re-read**. The category and opcode
  echoes stay correct, but the payload is all zeros. Target 0 and 1 (the dongle) still answer 0xA1.
- So **0xA0 persisting for ~450 ms is the "mouse asleep" signal**. The old "success marker with
  zero data" observation came from accepting 0xA0 as success.

**Conflict (HW vs SRC):** the Maya X 8K was observed to return 0xA0, 0xA1, 0xA2 and 0xA3
"depending on the command", and `lamzuctl` accepts 0xA0–0xAF plus an opcode echo; the five
verified reads work with that rule. The app accepts only 0xA1. The HW observation recorded the
values but not whether data under 0xA0/0xA2/0xA3 was valid, so it does not contradict the
app's rule. Treat only 0xA1 as success until per-command status logging (section 15) says
otherwise.

**Writes (Maya X + 8K dongle, 2026-12-12, profile 3 written and restored) [HW]:**
- A set reply is a full echo of the request with `[1] = 0xA1`.
- Occasionally the first 0xA1 reply belongs to the **previous** command (wrong category/opcode
  echo). Seen as the status sequence A1 (wrong echo), A0, A1, A1, needing a resend. Treat a
  0xA1 whose echo does not match as stale, and resend.

Other timing [SRC]:

- 100 ms (instead of 15) between send and read for: fw version (non-retry variants), EID,
  battery (non-retry), DPI stage read, bootloader version, erase.
- DPI colour read and macro delete use a 30 ms retry delay.
- *Set active DPI stage* (cat 1 0x02) is never retried: send, 15 ms, one read, 15 ms.
- Factory reset, enter/exit bootloader: no reply is read.
- No timeouts. Worst case `retrySetGet` ≈ 2.4 s. No command queue or mutex in the app. [SRC/INF]

The parsers check the echo only sometimes (profile, battery, DPI stages, fw version, EID).
There is no transaction ID: the feature report is a single "last reply" slot. Validate
`[1] == 0xA1`, `[5] == category`, `[6] == opcode` (and optionally `[3] == target`) on every reply.

### 2.4 Old vs new protocol [SRC]

`isNewProtocol` is a real firmware variant, set from the model's `IsNewProtocol`. **All 27
models in 1.0.40 have it set**, the Maya X included. In the old variant, toggle-style commands
(polling, LOD, sleep, and the booleans in section 9) carry no profile byte: value at `[7]` in
both request and reply, and gets send `[7] = 0`. Debounce, DPI table, active DPI, DPI colours,
profile and reset have no old/new branch. This document describes the new protocol only.

### 2.5 Worked examples

Constructed from the layouts above, not raw captures; byte `[2]` of a reply has not been
captured and is shown as `00`.

**Read: get polling rate, profile 1** (cat 1, op 0x80)

```
request  (65 B): 00 00 00 02 02 01 80 01 00 00 … 00
                 |  |  |  |  |  |  |  +-- [7] profile 1
                 |  |  |  |  |  |  +----- [6] opcode 0x80 (get polling)
                 |  |  |  |  |  +-------- [5] category 1
                 |  |  |  |  +----------- [4] length 2
                 |  |  |  +-------------- [3] target 2 = mouse
                 +--+--+----------------- [0] report ID, [1..2] zero
response (65 B): 00 A1 00 02 02 01 80 01 40 00 … 00
                    |                 |  +-- [8] rate code 0x40 = 4000 Hz  [HW: 0x40 seen at 4 kHz]
                    |                 +----- [7] profile echo
                    +----------------------- [1] status 0xA1 = valid
```

**Write: set polling rate to 1000 Hz, profile 1** (cat 1, op 0x00)

```
request  (65 B): 00 00 00 02 02 01 00 01 01 00 … 00     [8] = 0x01 (1000 Hz)
response (65 B): 00 A1 00 02 02 01 00 01 01 00 … 00     status 0xA1; echo of request [HW]
```

On status `< 0xA1` re-read without resending; on `> 0xA1` resend (section 2.3).

---

## 3. Device lifecycle

### 3.1 On arrival (device card) [SRC, `index.js` card builder]

1. After `onconnect` the app waits 200 ms.
2. *Get fw version* on target 2 (mouse). `"0.0.0.0"` means the mouse cannot be configured
   (asleep or absent).
3. *Get battery*. Wired: retried 3× at 500 ms until the charging flag is 1.
4. Wireless only: *get fw version* on target 0 (dongle), 10 ms, then *get paired VID/PID*
   (target 1) to identify the mouse model.
5. `isNewProtocol` set from the matched model.

While the device list is visible, the app polls every 1.5 s: fw version (target 2), dongle fw
version (target 0, wireless), EID.

### 3.2 Opening the settings page (`Oy` → `H0`) [SRC]

1. Open the event interface and install the handler (section 4). **No "enable notifications"
   command exists**; opening the interface is the only setup.
2. *Get fw version* (retry variant). `v0.0.0.0` disables the UI.
3. `H0` read order: profile (**loops until ≥ 1**) → sensor model (if `IsSensorModelCmd`) →
   polling → debounce → sleep → sensor offset / adaptive DPI / glass (where enabled) → LOD →
   angle tune → angle snap → button-combine / DPI indicator / X-Y (where enabled) → motion
   sync → ripple → hyper → battery → 20K FPS (if visible) → buttons, DPI table, colours,
   lighting, macros.

### 3.3 Sleep and link detection

- **Push:** event `04 06 00` = mouse gone (asleep, out of range), `04 06 01` = back. [SRC]
  The app does **not** re-read settings on `04 06 01`.
- **Pull:** while the mouse sleeps the dongle still answers with a success marker but
  *get profile* returns profile 0 [HW]; *get fw version* on target 2 yields no 0x81 echo
  → treated as `0.0.0.0` [SRC].
- **Wake:** no wake command exists. Wait for `04 06 01` or a successful poll. [SRC]
- **Pairing:** no pairing commands for 0x373E/0x37B0 devices; pairing exists only on VID 0x3554.
- **Re-link after a host profile switch [HW, Maya X + 8K dongle, 2026-12-12]:** a *set active
  profile* (§6.2) from the host makes the mouse re-link its 2.4 GHz connection. The write itself
  is acknowledged with 0xA1. Then:
  - For somewhere between 0 and ~1 s, target-2 commands answer **0xA0**: echo intact, zero
    payload, indistinguishable from a sleeping mouse. Twice the window outlasted the ~450 ms
    "asleep" rule (§2.3).
  - Then the device sends `04 06 01` (link up) plus `04 A5` (identity), sometimes twice ~0.6 s
    apart. A further short 0xA0 window (~0.5 s) can follow a link-up.
  - Once, a link-up and another 0xA0 window came 3.7 s after a switch that had read back cleanly
    at once.
  - No `04 06 00` was seen around any switch.
  - **Rule (lamzuctl):** after a profile write, and after every `04 06 01` / `04 A5`, treat
    0xA0 as "settling" for 2.5 s: keep re-reading every 15 ms until the window ends, and only
    then report the mouse asleep. Coalesce the link-up / identity events into one settings
    re-read.

  Trace (lamzud with `LAMZU_TRACE=1 --verbose`, before the settle rule; profile 2 → 1):

  ```
  op=05 (set profile)  reads=1  status=[A1]       -> ready
  op=85 (get profile)  reads=31 status=[A0 x31]   -> "mouse asleep"  (~470 ms of 0xA0)
  event: Link { connected: true }                 (+ 04 A5 LinkIdentity)
  re-read: op=85 [A1], op=81 [A1], op=80 reads=31 [A0 x31] -> "mouse asleep" (still settling)
  event: LinkIdentity; Link { connected: true }   (~0.6 s later)
  re-read: all A1
  next switch: op=05 [A1], op=85 [A1] at once ... Link { connected: true } 3.7 s later,
               then op=80 [A0 x31] during the re-read it triggered
  ```

---

## 4. Push events (input report 4, MI_01 FFA0:0001)

hidapi `read()` on the event handle returns `[0] = 0x04`, `[1]` = event type, `[2..8]` payload.
[HW: report ID 4, 8 data bytes] [SRC: handler `Pv`, which prefixes the literal "04"]

| `[1]` | Event | Payload | App reaction |
|---|---|---|---|
| 0x01 | DPI changed on mouse | `[2]` active stage (1-based), `[3..4]` X u16 BE, `[5..6]` Y u16 BE | updates UI, no read |
| 0x02 | profile changed | not parsed by the app (`[2]` = profile? [INF]) | waits for idle, full re-read (`H0`) |
| 0x03 | battery | `[2]` percent, `[3]` charging (1 = yes). **Order is reversed vs the 0x83 reply.** | updates if `[2] > 0`; shows 99 when charging at 100 |
| 0x06 | link | `[2]` 0 = disconnected/asleep, 1 = connected | disables / re-enables UI |
| 0x07 | LOD changed | `[2]` raw LOD code (section 8.1) | updates UI |
| 0x08 | polling changed | `[2]` raw rate code (section 7.3) | updates UI |
| 0x0D | performance mode changed | `[2]` hyper (1 = Competition), `[3]` 20K FPS | updates UI; if `[2] == 0` the app **writes** 20K FPS off |
| 0xA5 | Orcus V2 (LM20) only | `[2] == 1 && [3] == 1` → disconnect | as 0x06/0 |

Not handled: report ID 5, other type bytes.

**Hardware capture (Maya X, 8K dongle 373E:001E, 2026-12-12) [HW]:** events arrive as soon as the
FFA0:0001 interface is opened. There is no enable command.

```
04 01 01 06 40 06 40 00 00   DPI button -> stage 1, 1600 x 1600
04 01 02 0c 80 0c 80 00 00   DPI button -> stage 2, 3200 x 3200
04 06 01 00 ...              link up (mouse reachable over 2.4 GHz)
04 a5 37 3e 00 ...           always follows 04 06 01 on the Maya X: [2..3] = VID 0x373E
04 06 00 00 ...              link down: USB cable plugged in, or auto-sleep
                             (fired 62 s after last activity with sleep time = 60 s)
04 03 64 00 ...              battery 100 %, not charging ([2] pct, [3] charging)
```

- 0xA5 is **not** Orcus-only. On the Maya X it means "link identity" and carries the VID. Treat it as
  informational. Only the Orcus V2 handler interprets `[2]==1 && [3]==1` as a disconnect.
- 04 06 01 can be sent twice in a row. Treat link events as idempotent.
- No profile-change event was seen. The Maya X has no profile button, so this is untested.
- Battery events seem to be sent on reconnect, not on a timer (only one in 150 s).
- Host writes to an **inactive** profile emit no push events (no `04 08` / `04 07`) [HW].
  Host writes to the active profile: untested.
- **Polling may wake the mouse (unconfirmed).** In a read-only probe, commands to target 2 returned
  status 0xA0 (asleep) for about 9 s, then 0xA1. That suggests repeated queries wake the mouse, or the
  owner moved it. See E2 in docs/SPEC.md.

Recommendation: be event-driven via a second handle on FFA0:0001, keep a slow poll as
fallback, and re-read everything on `04 06 01` and `04 02`.

**Conflict (audit 1 vs audit 3):** a second handler `hy` expects `[1] == 0x0A` with a
sub-type (1 DPI, 2 polling, 64 battery). Audit 1 traces it to the VID 0x3554 class (input
report 8, StatusChanged); audit 3 guessed "alternate firmware". Audit 1's reading is the more
specific SRC finding; it does not apply to the Maya X.

---

## 5. Commands: device information

All on category 0x00 unless noted. "Scope" = per-profile (profile byte at `[7]`) or global.

### 5.1 Get firmware version — cat 0x00, op 0x81 — [HW] [SRC `sm.getFirmwareVersion*`]

- Request: `[3]` target (2 mouse, 0 dongle, 1 dongle secondary), `[4] = 0x10`, `[6] = 0x81`.
- Response: `[6] = 0x81`; version `[7].[8].[9].[10]` in **decimal** (major.minor.patch.build);
  `[11..12]` = USB PID u16 BE (`sm.GetUSBPID` reads this on target 1).
- Scope: global.
- HW: mouse payload `00 00 00 12 00 1c` → **0.0.0.18**, PID 0x001C (Maya X wired). This is the
  real version; the current Maya X release is `v0.0.0.19`. Comparison value used by the app:
  `major·10000 + minor·1000 + patch·100 + build`.
- HW: dongle payload `00 00 00 12 00 37 b0 00 01` → 0.0.0.18.
  **Conflict / open:** under the `[11..12]` = PID rule the dongle's PID field would read
  0x0037, which matches nothing; audit 3 reads the tail as VID 0x37B0 + 0x0001 (the `_8KDongleIDVD`
  value) [INF]. Unresolved.
- `0.0.0.0` (no echo) = mouse asleep/unreachable.
- Bootloader version is a different command (cat 0xB0 op 0x80), formatted in **hex** from `[9..12]`.

### 5.2 Get EID — cat 0x00, op 0x82 — [SRC `sm.getEID`, `sm.getDonglePR`]

- Request: `[3] = 0x02`, `[4] = 0x01`, `[6] = 0x82`. Response `[7]` = EID. Global.
- Colourway/edition ID (selects `Device_<eid>.png`). **Not an encryption key.** The app also
  sends the identical packet as "dongle PR"; `== 1` limits wireless polling to ≤ 4 kHz.

### 5.3 Get battery — cat 0x00, op 0x83 — [HW] [SRC `sm.getBatPer`]

- Request: `[3] = 0x02`, `[4] = 0x02`, `[6] = 0x83`.
- Response valid only if `[1] == 0xA1 && [4] == 0x02 && [6] == 0x83`.
  `[7]` = charging (1 = charging), `[8]` = percent 0–100. [HW: charging first, then percent]
- The app shows 99 % when charging at 100.

### 5.4 Get paired VID/PID — target 0x01, cat 0x00, op 0x8B — [SRC `GetDevicePID`]

- Request: `[3] = 0x01`, `[4] = 0x06`, `[6] = 0x8B`, `[7] = 0x02`.
- Response: `[9..10]` VID BE, `[11..12]` PID BE of the mouse behind the dongle.
  Maya X answers 37B0:001C, which the app maps to 373E:001C.
- Collides with cat 1 op 0x8B (hyper mode) on target 2.

### 5.5 Get sensor model — cat 0x01, op 0x8F — [SRC `sm.getSensorModel`, `H0`]

- Request: `[3] = 0x02`, `[4] = 0x01`, `[5] = 0x01`, `[6] = 0x8F`. No profile. Response `[7]`. Global.
- Read only when `IsSensorModelCmd` (= 1 for Maya X).

| `[7]` | Sensor | LOD options (mm) | DPI max | DPI step |
|---|---|---|---|---|
| 0 | keep model config | model | model | 50 |
| 1 | PAW3395 | 1, 2 | 26000 | 50 |
| 2 | PAW3950 | 0.7, 1, 2 | 30000 | 50 |
| 4 | PAW3955 | 0.7, 1, 1.3, 1.5, 1.7 | 40000 (50000 if config says so) | **1** |

Value 4 also switches the LOD decoder (section 8.1).

### 5.6 Get DPI max — cat 0x01, op 0x8C — [SRC `sm.GetDPIMax`, unused by UI]

- Request: `[4] = 0x02`, `[5] = 0x01`, `[6] = 0x8C`. No profile. Response `[7..8]` u16 BE. Global.
- The UI takes the max from the model config / sensor model instead. Cross-check only.

---

## 6. Commands: profiles

### 6.1 Get active profile — cat 0x00, op 0x85 — [HW] [SRC `sm.getProfileID`]

- Request: `[3] = 0x02`, `[4] = 0x01`, `[6] = 0x85`.
- Response: valid only if `[1] == 0xA1 && [6] == 0x85`; `[7]` = active profile, **1-based**.
  0 = mouse not answering [HW].
- Global.

### 6.2 Set active profile — cat 0x00, op 0x05 — [SRC `sm.setProfileID`]

- Request: `[3] = 0x02`, `[4] = 0x01`, `[6] = 0x05`, `[7]` = profile (**1-based**).
- Response: `[7]` = new profile. Retried with `retrySetGet`.
- Side effect in the app: full settings re-read, then 500 ms wait. Global.
- **[HW] The switch re-links the radio** (§3.3): the write answers 0xA1, then target-2 commands
  answer 0xA0 for 0 to ~1 s+, then `04 06 01` + `04 A5` arrive, sometimes twice. A read-back of
  the profile (§6.1) right after the write must ride out that window rather than take the 0xA0
  for sleep. `lamzu-core` (`set_active_profile`) opens a 2.5 s settle window, re-reads the
  profile until the new one shows, and fails with "write not applied" only if another profile
  still reads back when the window ends.

### 6.3 Profile count — **Conflict**

| Source | Count |
|---|---|
| Audit 2 [SRC]: `profileSelect` defaults to "1","2","3"; only the 0x3554 loader rebuilds it as 1..4; `H0` indexes `profileSelect[n-1]`, so 4 or 5 would break the UI | **3** for 0x373E/0x37B0 |
| Audit 3 [SRC]: "`profileSelectValue` 1..4" | 4 (likely conflating the 0x3554 path) |
| Previous PROTOCOL.md / `types.rs DEFAULT_PROFILE_COUNT` | 5 (no source basis found) |

Working assumption: **3 profiles**. Do not send *set profile* 4 or 5 until a read-only HW test
(section 15) shows what profiles 4 and 5 return.

### 6.4 Reset profile — cat 0x00, op 0x0D — [SRC `sm.resetProfile`, unused by UI]

- Request: `[3] = 0x02`, `[4] = 0x01`, `[6] = 0x0D`, `[7]` = profile (presumably 1-based [INF]).
- Never called by the official UI. Same opcode as cat 1 *set X/Y split*. Treated as dangerous
  (section 13); untested.

---

## 7. Commands: polling rate, DPI and DPI colours

### 7.1 Get polling rate — cat 0x01, op 0x80 — [HW] [SRC `sm.getPollingRate`]

- Request: `[3] = 0x02`, `[4] = 0x02`, `[5] = 0x01`, `[6] = 0x80`, `[7]` = profile.
- Response: `[8]` = rate code. Per-profile. Worked example in section 2.5.

### 7.2 Set polling rate — cat 0x01, op 0x00 — [SRC `sm.setPollingRate`, UI `L2`]

- Request: as get with `[6] = 0x00`, `[8]` = rate code.
- Per-profile. App waits 200 ms; changes nothing else.

### 7.3 Rate codes [SRC `v2`] [HW for 0x40]

| Hz | 125 | 250 | 500 | 1000 | 2000 | 4000 | 8000 |
|---|---|---|---|---|---|---|---|
| code | 0x08 | 0x04 | 0x02 | 0x01 | 0x20 | 0x40 | 0x80 |

0x10 on read is normalised to 1000 Hz (legacy). VID 0x3554 uses a **different** table
(2000 = 0x10, 4000 = 0x20, 8000 = 0x40); do not mix.

### 7.4 Offered rates [SRC card builder]

- Wired Maya X (`PollingRateWired`): 125, 250, 500, 1000.
- Wireless, chosen by dongle PID / product name:
  1K dongle → 125–1000; 4K dongle → 125, 500, 1000, 2000, 4000;
  **8K dongle (owner) → 500, 1000, 2000, 4000, 8000** (125/250 not offered).
- EID/"dongle PR" `== 1` caps wireless at 4 kHz.

### 7.5 Get DPI stage table — cat 0x01, op 0x81 — [HW] [SRC `sm.getDPIStageInfo`]

- Request: `[3] = 0x02`, `[4] = 0x0A`, `[5] = 0x01`, `[6] = 0x81`, `[7]` = profile, `[8] = 6`
  (the app always asks for 6). The app waits 100 ms before reading.
- Response: valid if `[1] == 0xA1 && [6] == 0x81`. `[7]` profile, **`[8]` = stage count N**
  (stages 1..N are enabled; no bitmask), then stage *i* (0-based): X = u16 BE `[9+4i..10+4i]`,
  Y = u16 BE `[11+4i..12+4i]`. Per-profile.
- The reply's length byte `[4]` is **2 + 4·N**, not the 0x0A sent. In a full 64-byte capture,
  slot 6 and beyond are zero [HW].

### 7.6 Set DPI stage table — cat 0x01, op 0x01 — [SRC `sm.setDPIStageInfo`]

- Request: `[4] = 0x1A` (always, even if N < 6), `[5] = 0x01`, `[6] = 0x01`, `[7]` = profile,
  `[8]` = N, `[9..]` = N × (X_hi X_lo Y_hi Y_lo), rest 0. Per-profile.
- **`[8]` is the only way to add or remove stages.** No separate count opcode.
- Shrinking N zeroes the hidden slots on the device; growing N re-exposes zeros. The host must
  supply values for new stages when growing [HW].
- Valid N: **1..5** (`DPIMaxStageNum` = 5 for every model; the UI removes "6"). Do not write 6. [SRC/INF]
- DPI range: **50..DPIMax** (Maya X 30000), step 50 (1 for sensor 4); values floored to the step.
- With X/Y split off, write Y = X (the app does; the firmware does not [HW], see 7.11).

### 7.7 Get active DPI stage — cat 0x01, op 0x82 — [HW] [SRC `sm.getActiveDPI`]

- Request: `[4] = 0x02`, `[5] = 0x01`, `[6] = 0x82`, `[7]` = profile. Response `[8]` = stage, **1-based**.

### 7.8 Set active DPI stage — cat 0x01, op 0x02 — [SRC `sm.setActiveDPI`]

- Request: `[4] = 0x02`, `[5] = 0x01`, `[6] = 0x02`, `[7]` = profile, `[8]` = stage (**1-based**).
- Not retried by the app (send, 15 ms, one read). Idempotent, so retrying is harmless [INF].
- The app also rewrites the whole stage table afterwards; that is a UI artefact [INF].

### 7.9 Edit one stage value (helper) — [SRC `sm.setActiveDPIValue`]

Read 0x81 → copy `[9 .. 9+4N)` into a 0x01 request → overwrite stage *s* (1-based) at
`[9+4(s-1) .. +3]` → write with `[8] = N`. The UI only lets the active stage be edited.

### 7.10 Change stage count (helper) — [SRC `sm.setDPIStageNum`, UI `Y2`]

1. Set active stage to `min(active, n)` (op 0x02).
2. Read the table (0x81).
3. If growing, fill stages whose X == 0 with 400 / 800 / 1600 / 3200 / 6400 / DPIMax (X = Y).
4. Write with `[8] = n`.

Step 3 is required: hidden slots read back as zero after a shrink (7.6) [HW].

### 7.11 X/Y split — cat 0x01, get 0x8D / set 0x0D — [SRC `sm.get/setDPIXYOnOff`, UI `cv`]

- Get: `[4] = 0x02`, `[7]` = profile; `[8] == 1` = split on. Set: `[8] = 0|1`. Per-profile.
- Side effect (app): rewrites the stage table (Y = X when turning off). Gated by `DPIXYEnable` (1 on Maya X).
- The firmware does **not** rewrite Y = X when split is turned off; the host must rewrite the
  stages, as the web app does [HW].
- Opcode 0x0D collides with cat 0 *reset profile*.

### 7.12 DPI stage colours — cat 0x02, get 0x81 / set 0x01 — [HW] [SRC `sm.Get/SetDPIStageColors`]

- `[4] = 0x13`, `[5] = 0x02`, `[7]` = profile; set: `[8..25]` = 6 × (R, G, B); the UI fills N
  triplets, rest 0. Get: triplet *i* at `[8+3i..10+3i]`. Per-profile. Read uses a 30 ms retry delay.
- Maya X defaults: FF0000, 0000FF, 00FF00, FF00FF, FFFF00, FFFFFF.
- Read and write both work on the Maya X (written, read back, restored) [HW]. What the mouse does
  with these colours (it has no exposed mouse lighting) is unknown.

---

## 8. Commands: LOD and debounce (both op 0x88 / 0x08; category disambiguates)

### 8.1 LOD — **cat 0x01**, get 0x88 / set 0x08 — [SRC `sm.get/setLOD`, UI `I2`]

- Get: `[4] = 0x02`, `[5] = 0x01`, `[6] = 0x88`, `[7]` = profile → `[8]` code.
  Set: `[6] = 0x08`, `[8]` = code. Per-profile. App waits 200 ms.
- Encode (mm → code): r < 1 → `r·10 | 0x80` (0.7 → 0x87); 1 < r < 2 → `floor(r)<<4 | (r·10 mod 10)`
  (1.3 → 0x13, 1.5 → 0x15, 1.7 → 0x17); else r (1 → 0x01, 2 → 0x02).
- Decode: default sensors: `< 0x80` → mm, else `(v − 0x80)/10`. Sensor 4 (PAW3955):
  `≥ 0x80` → `(v − 0x80)/10`; 1 or 2 → mm; else `((v>>4)·10 + (v & 0xF))/10`.
- Maya X options: 0.7, 1, 2 mm (0x87, 0x01, 0x02).
- Greyed out in the UI while glass mode is on (LM20 only).

### 8.2 Debounce — **cat 0x00**, get 0x88 / set 0x08 — [SRC `sm.get/setDebounceTime`, UI `A2`]

- Get: `[4] = 0x02`, `[5] = 0x00`, `[6] = 0x88`, `[7]` = profile → `[8]` ms.
  Set: `[6] = 0x08`, `[8]` = ms. Per-profile. No old/new branch.
- Range **0–15 ms**, step 1. The app confirms once per session (too low → chatter/double
  clicks; 2–4 ms recommended). App waits 200 ms.

---

## 9. Commands: sensor features (cat 0x01, per-profile, bool 0/1)

Shape: get `[4] = 0x02`, `[5] = 0x01`, `[6]` = get-op, `[7]` = profile → `[8]`;
set `[6]` = set-op, `[8]` = value. App waits 200 ms after each set. None changes another setting. [SRC]

| Setting | Get | Set | Value | Notes |
|---|---|---|---|---|
| Motion sync | 0x89 | 0x09 | 0/1 | `sm.get/setMotionSync`, UI `B2` |
| Angle snap | 0x84 | 0x04 | 0/1 | cat 1. Cat 2 0x84/0x04 is DPI indicator (section 12.8) |
| Ripple control | 0x8A | 0x0A | 0/1 | `sm.get/setRippleControl` |
| Angle tune | 0x94 | 0x14 | i8, **−30..+30** | two's complement (0 → 0x00); decode `v ≤ 30 ? v : v − 256`. [HW: −10 round-tripped] Written on slider release. Gated by `AngleTuneEnable` (1 on Maya X) |

Other cat-1 sensor commands (not on Maya X per `env-models.json`; see section 12.9): glass mode,
sensor offset, adaptive DPI.

---

## 10. Commands: performance modes and sleep

### 10.1 Performance mode ("hyper") — cat 0x01, get 0x8B / set 0x0B — [SRC `sm.get/setHyperMode`, UI `r0`/`$2`/`jL`]

- Get: `[4] = 0x02`, `[7]` = profile → `[8]`. Set: `[8]` = value. Per-profile.
- **`1` = Competition Mode, `0` = High-Speed Mode** (decided by UI labels; variable names are misleading).
- Switching to Competition shows a power-consumption confirmation in the app.

### 10.2 20K FPS ("tracking mode") — cat 0x01, get 0x93 / set 0x13 — [SRC `sm.get/setTrackingMode`, UI `p2`]

- Get: `[4] = 0x02`, `[7]` = profile → `[8] == 1`. Set: `[8] = 0|1`. Per-profile. App waits 100 ms.
- Shown when mouse fw value ≥ 16 or `_20KFPS` is set; Maya X 0.0.0.18 → shown.
- **Requires Competition** (see section 11).

### 10.3 Sleep time — cat 0x00, get 0x87 / set 0x07 — [SRC `sm.get/setSleepTime`, UI `D2`]

- Get: `[4] = 0x03`, `[5] = 0x00`, `[6] = 0x87`, `[7]` = profile → `[8..9]` u16 BE **seconds**.
- Set: `[6] = 0x07`, `[8]` = s >> 8, `[9]` = s & 0xFF.
- Read sentinels 0x0000, 0xFF00, 0xFFFF = disabled/unknown.
- Allowed values (discrete): Maya X **10, 30, 60, 300, 600, 1800 s**. LM20 family / Thorn V2
  (54H20) / Orcus: 60, 300, 600, 900, 1200, 1500 s.
- Scope: **stored per profile** [HW]: setting profile 3 changed profile 3 and left profile 1
  unchanged. Open: whether only the active profile's value takes effect.

---

## 11. Dependency rules [SRC unless noted]

| # | Trigger | Rule / side effect | Enforced by |
|---|---|---|---|
| 1 | Set 20K FPS = 1 | Only allowed when performance = Competition (0x8B = 1); UI control disabled otherwise. Whether firmware refuses 20K FPS in High-Speed is untested | app UI; lamzuctl blocks it host-side |
| 2 | Set performance = High-Speed (0x0B `[8]=0`) | App immediately sends 20K FPS = 0 (0x13 `[8]=0`) | app; **lamzuctl must replicate** |
| 3 | Event `04 0D 00 xx` | App sends 20K FPS = 0 | app |
| 4 | Set performance = Competition | Confirmation only; 20K FPS stays off | app UI |
| 5 | "High-Speed cannot be used with 2K/4K/8K polling" | String exists (`HyperModeTips`) but **no code enforces it**; no polling ↔ mode interlock in 1.0.40. **[HW]: firmware has no interlock either; 8000 Hz is accepted in High-Speed.** `types.rs` doc claim is wrong | nobody |
| 6 | Motion sync | No dependency on polling or mode | — |
| 7 | X/Y split off | Write Y = X for every stage | app |
| 8 | Change stage count | Clamp active stage to ≤ n first, then rewrite table; grow fills defaults | app |
| 9 | Stage count | 1..5 | app UI |
| 10 | DPI value | 50..DPIMax, step 50 (1 for sensor 4) | app UI |
| 11 | Sensor model (0x8F) | Sets LOD options, DPI max, DPI step, LOD decoder | app |
| 12 | Polling options | Depend on wired / dongle type; 8K dongle: 500–8000 | app UI |
| 13 | Debounce | 0–15 ms; confirm once | app UI |
| 14 | Glass mode on | LOD control disabled (LM20 only) | app UI |
| 15 | Sleep | Only the discrete values of the model's list | app UI |
| 16 | Profile switch | App re-reads every setting (all per-profile except glass, sensor model, DPI max, EID, profile itself) | app |
| 17 | Buttons | At least one button must remain Left Click | app only (firmware behaviour unknown) |
| 18 | Macro delete | Rebind buttons that reference it first (app only rebinds Right/Middle/Back/Forward) | app (partial) |

---

## 12. Post-v1: buttons, macros, lighting, LM20 extras

None of this is hardware-tested. All [SRC] (`index-CG8bcIP7.js`: encoder `q2`, reader `qM`,
macros `iy`/`uy`/`d0`/`fy`, lighting `N2`/`dy`/`Sv`/`y2`/`nv`) unless tagged.

### 12.1 Set button — cat 0x03, op 0x00 — [SRC `sm.SetButton`]

| idx | Value |
|---|---|
| 3 | 0x02 |
| 4 | 5 + N |
| 5 | 0x03 |
| 6 | 0x00 |
| 7 | profile |
| 8 | button ID |
| 9 | 0x00 |
| 10 | function type |
| 11 | N (data length) |
| 12.. | function data |

Per-profile. Remapping can leave the mouse with no left click (blocklist note, section 13).

### 12.2 Get button — cat 0x03, op 0x80 — [SRC `sm.GetButton`]

Request: as set with type 0xFF, N = 10, no data. Response: `[10]` type, `[11]` length [INF],
`[12..]` data.

### 12.3 Button IDs [SRC `Q2`]

Left 0x01, Right 0x02, Middle 0x03, Back 0x04, Forward 0x05, **DPI button 0x14** (surprising;
needs HW). `KeyBindingSeq` in the model config is unused.

### 12.4 Function types (enum `vue`; applies to 0x373E/0x37B0)

| Type | Name | N | Data |
|---|---|---|---|
| 0x00 | Disable | 0 | — |
| 0x01 | Mouse button | 1 | code: 1 L, 2 R, 3 M, 4 Back, 5 Fwd, 6–8 Btn6–8, 0x10 Scroll up, 0x11 Scroll down, 0x12 DPI+, 0x13 DPI−, 0x14 DPI loop up, 0x15 DPI loop down |
| 0x02 | X-click (rapid/double) | 5 | 0x01, button, count u8, interval ms u16 BE (≥ 10). Double click = `01 01 02 00 64` |
| 0x04 | Keyboard | 2 | modifier mask, HID keyboard usage ID |
| 0x05 | Consumer | 2 | usage u16 **BE** (e.g. Play/Pause 0x00CD, Vol+ 0x00E9, Mute 0x00E2, Calculator 0x0192) |
| 0x07 | DPI | 1 or 5 | 1 up, 2 down, 6 cycle up, 7 cycle down; Lock: `05 Xhi Xlo Yhi Ylo` |
| 0x08 | Profile | 1 | 3 = loop up (1 up, 2 down, 4 loop down) |
| 0x0D | Polling cycle | 1 | 3 = loop up |
| 0x0E | LOD cycle | 1 | 3 = loop up |
| 0x10 | Macro, run N times | 3 | macro ID u16 BE, count u8 |
| 0x11 | Macro, while held | 2 | macro ID u16 BE |
| 0x12 | Macro, toggle | 2 | macro ID u16 BE |
| 0x14 | Perf-mode toggle | 1 | 0x00 |
| 0x06, 0x09, 0x0A, 0x0C, 0x0F, 0x13 | Power keys, FN, Tilt, Battery, Pairing, Lighting | ? | not used by the UI; no layout |

Modifier mask: 0x01 LCtrl, 0x02 LShift, 0x04 LAlt, 0x08 LGUI, 0x10 RCtrl, 0x20 RShift,
0x40 RAlt, 0x80 RGUI. The previous doc's "Ka" type list is the VID 0x3554 enum and is **wrong**
for these devices.

### 12.5 Button combine — cat 0x03, get 0x81 / set 0x01

`[7]` profile, `[8]` 0/1. `CombineKeyEnable` = 0 for every model; never called; semantics unknown.

### 12.6 Macros — cat 0x04 — [SRC `uy`, `gy`]

Slots: **3**, IDs 1..3, sent as u16 BE. Repeat mode lives in the button binding (types 0x10–0x12).

| Op | Name | Request | Response |
|---|---|---|---|
| 0x01 | Allocate | `[4]=6`, `[7..8]` ID, `[9..12]` total size u32 BE | status |
| 0x03 | Write chunk | `[4]=7+n`, `[7..8]` ID, `[9..12]` offset u32 BE, `[13]` n (≤ 51), `[14..]` data | status |
| 0x81 | Get size | `[4]=6`, `[7..8]` ID | `[9..12]` size u32 BE |
| 0x83 | Read chunk | `[4]=7+n`, `[7..8]` ID, `[9..12]` offset, `[13]` n (app uses 50) | data from `[14]` |
| 0x02 | Delete | `[4]=2`, `[7..8]` ID | status (app waits 2 × 15 ms, 30 ms retry delay) |

Event encoding (no header/terminator; length from allocation):

| Byte | Args | Meaning |
|---|---|---|
| 0x01 | 1 | mouse button state mask after event (1 L, 2 R, 4 M, 8 Back, 16 Fwd) |
| 0x02 / 0x03 | 1 | key down / up (HID usage) |
| 0x09 / 0x0A | 1 | modifier down / up (mask) |
| 0x10 | 1 | wheel: 0x01 up, 0xFF down |
| 0x20 / 0x21 / 0x22 / 0x23 | 1 / 2 / 3 / 4 | delay ms, u8 / u16 / u24 / u32 BE |

Safe upload procedure [INF]: allocate → write all chunks checking each status (the app does
not retry chunks) → read back and compare → **only then** bind a button. Max macro size unknown.

### 12.7 Lighting — cat 0x02 — [SRC `sm.SetLightEffect`, `SetLightness`]

- Mouse lighting: `LightEnablePID` is empty for every model → **no current mouse exposes
  lighting**. Receiver LEDs only (Thorn V2 54H20, LM20 8K receiver PID 0x48).
- Target: 0x02 wired, else `LightDeviceID` = 0x01.
- Set effect (op 0x00): `[4]` 5 + N, `[7]` profile, `[8]` zone (0xFF all; 0x05/0x03/0x04 = LED1/2/3
  on 3-LED receivers), `[9]` mode, `[10]` 0x00, `[11]` speed 1..6, `[12..]` RGB (app sends N = 3).
- Get effect (op 0x80): `[4]` 26, `[7]` profile, `[8]` zone → `[9]` mode, `[11]` speed, `[12..32]` up to 7 RGB.
- Brightness set (op 0x02): `[4]=3`, `[7]` profile, `[8]` sub (1 wired, 0 wireless) [INF], `[9]` 0..255.
  Get (op 0x82): response `[9]`.
- Modes: 0 off, 1 spectrum, 2 wave, 3 rainbow breathing, 4 single colour, 5 breathing,
  6 battery, 7 rainbow, 9 marquee, 0x0A polling indicator, 0x0B DPI indicator,
  0x0C signal quality, 0x0E click feedback, 0x0F move feedback.

### 12.8 DPI indicator — cat 0x02, get 0x84 / set 0x04

`[7]` profile, `[8]` 0/1. `DPIIndicatorEnable` = 0 on every model; never sent.

### 12.9 LM20-family extras (not on the owner's Maya X, wired PID 0x001C)

| Feature | Cat / ops | Layout | Scope / gate |
|---|---|---|---|
| Glass mode | 1 / 0x8E get, 0x0E set | `[4]=1`, set `[7]=0/1`; get → `[7]` | **global**; `GlassModeEnable` (LM20 except Orcus V2) |
| Sensor centre offset | 1 / 0x95, 0x15 | `[4]=3`, `[7]` profile, `[8]=0`, `[9]` i8 −5..+5; read >100 → negative | per-profile; `SensorOffsetEnable` |
| Adaptive DPI curve | 1 / 0x9A get, 0x1A set | set: `[4]=4+4P`, `[7]` profile, `[8]` enable, `[9]=0`, `[10]` P, `[11..]` P × (speed u16 BE, ratio×100 u16 BE). Get: `[4]=9` → `[8]` enable, **`[12]` P, points from `[13]`** (shifted by 2 vs write; verify) | per-profile; `DynamicSensivtyEnable` |
| Fast actuation | **0** / 0x9A, 0x1A | `[4]=3`, `[7]` profile, `[8]` left 0/1, `[9]` right 0/1 | per-profile; `bhopWheelEnable` |
| Scroll bhop | 0 / 0x99, 0x19 | `[4]=4`, `[7]` profile, `[8]` mode (0 off, 2 up, 3 down), `[9..10]` window ms u16 BE (200–1000) | per-profile; `bhopWheelEnable` |

Note 0x9A/0x1A means fast actuation in cat 0 and adaptive DPI in cat 1.

---

## 13. Dangerous commands — blocklist

Match on **(target, category, opcode)**, never opcode alone. hidapi indices. [SRC]

| Target | Cat `[5]` | Op `[6]` | Params | App method | Effect |
|---|---|---|---|---|---|
| any | 0x00 | **0x00** | `[4]=1`, `[7]=0xB0` | `enterBL` | **reboots into bootloader** (re-enumerates as BL PID) |
| any | 0x00 | **0x00** | `[4]=2`, `[7]=0xC0`, `[8]=01/02/none` | `defaultDevice*` | **factory reset** (app sends to target 2, then target 0 on wireless) |
| 2 | 0x00 | **0x0D** | `[4]=1`, `[7]` profile | `resetProfile` | wipes a profile; unused by UI |
| 0 | 0x00 | **0x10** | `[4]=8`, `[7..10]` VID, PID | `SetUSB1KIDVDPID` | **rewrites receiver USB VID/PID** |
| any | **0xB0** | 0x01 | `[4]=8` | `erase` | flash erase |
| any | **0xB0** | 0x02 | `[4]=n+5`, `[7]` n, `[8..11]` addr BE, `[12..]` data XOR 0x55 | `program` | flash program |
| any | **0xB0** | 0x04 | `[7]=0xB0` / `[7]=0x01` | `exitBL` / `exitNormal` | leave bootloader / reboot |
| any | 0xB0 | 0x80 / 0x83 | — | `getBLFWVer` / `verify` | harmless reads, BL mode only |
| 2 | 0x04 | 0x01 / 0x02 / 0x03 | — | macros | flash writes (section 12.6) |
| 2 | 0x03 | 0x00 | — | `SetButton` | can remove left click |

Policy for `lamzuctl`: allow reads (op ≥ 0x80) in cat 0x00/0x01/0x02 plus an explicit
allowlist of writes. Hard-block cat 0x00 op 0x00, cat 0x00 op 0x0D, cat 0x00 op 0x10 and all
of cat 0xB0. Never open a device whose PID is a bootloader PID.

---

## 14. Atlantis (VID 0x3554): 16-byte "Compx" protocol

Used only for VID 0x3554 (class `Tie`). Does **not** apply to the Maya X. [SRC]

- Transport: **output** report ID 8, 16 bytes; reply as input report ID 8 on the same handle.
  `commonDelay` 20 ms.
- `data[0]` = command, `data[1..14]` payload,
  `data[15] = (0x55 − (Σ data[0..14] & 0xFF)) − 8` mod 256.
- Reply matches when length is 16 and `data[0] == cmd`.
- Commands in use: 1 EID/challenge, 4 battery (`[5]` %, `[6]` charging), 5 enter pairing,
  6 pair result (3 = paired), 7 write EEPROM byte, 8 read EEPROM buffer, 14 get profile
  (+1), 15 set profile, 18/29 fw version. Profiles 1..4. EEPROM offset table (ReportRate 0,
  DPIValue 12, KeyFunction 96, Macro 768, …) applies here only.
- Status event: input report 8 with `data[0] == 10`; `data[5]` 1 = DPI, 2 = polling, 64 = battery.
- Different polling codes (section 7.3) and button enum (`Va`: Disable 0, MouseKey 1, DPISwitch 2, …).
- Dangerous: 5, 7, 9, 11, 12, 13, 15, 17, 240. The previous doc's "eS enum" belongs here; its
  long-range / 4K-dongle-RGB / music / KBC entries no longer exist in 1.0.40.

---

## 15. Open questions / hardware verification checklist (Maya X + 8K dongle)

Hardware already verified (previous PROTOCOL.md "Verified Commands (Maya X 8K)"):
get profile (cat 0 0x85), get polling rate (cat 1 0x80, 0x40 at 4 kHz), get battery
(cat 0 0x83, charging before percent), get active DPI stage (cat 1 0x82), get DPI stages
(cat 1 0x81, length 0x0A accepted), fw version bytes, interface/usage layout, profile 0 while
asleep. Verified 2026-12-12 by writing profile 3 and restoring: set echo and stale-reply
resend (2.3), DPI table length/zeroing (7.5, 7.6), X/Y split (7.11), DPI colours (7.12),
angle tune sign (9), sleep scope (10.3), High-Speed + 8 kHz (11), inactive-profile write
events (4). Reads first; writes only on a profile you can restore.

- [ ] **Status byte:** log `[1]` for every command, including repeated reads after a write.
      Is data under 0xA0/0xA2/0xA3 ever valid? Does re-reading without resend turn 0xA0 into 0xA1?
      (Partly answered: writes reply A1 with a full echo; a stale A1 from the previous command
      can arrive first, see 2.3.)
- [ ] **Profile count:** *get polling rate* and *get DPI table* with `[7]` = 4 and 5 (read-only).
      Junk, error status, or real data? Decide 3 vs 5.
- [ ] **Stage count:** what does `[8]` of the 0x81 reply hold on the Maya X (≤ 5 expected)?
- [ ] **Dongle fw reply tail:** dump `[7..16]` of 0x81 for targets 0, 1, 2. Where is the PID?
- [ ] **Paired VID/PID:** run 5.4 on the dongle; expect 37B0:001C.
- [ ] **Sensor model / DPI max:** read 0x8F and 0x8C; expect 2 (PAW3950) / 30000.
- [ ] **Push events:** open FFA0:0001, press the DPI button, switch profile, change polling via a
      button, let the mouse sleep and wake. Confirm layouts; record `[2]` of `04 02`. Do events
      arrive with no prior handle open?
- [x] **Sleep scope:** stored per profile (profile 3 changed, profile 1 unchanged).
- [ ] **Sleep effect:** does only the active profile's sleep value take effect?
- [x] **High-Speed + 8 kHz:** no firmware interlock; 8000 Hz accepted in High-Speed.
- [ ] **20K FPS gate:** with performance 0, write 20K FPS 1 and read back. Does firmware refuse?
      (lamzuctl blocks it host-side.)
- [ ] **LOD readback:** read raw codes for 0.7 / 1 / 2 mm.
- [x] **Set-command echo:** a set reply is a full echo with 0xA1 (2.3, 2.5).
- [x] **Profile switch re-link:** 0xA0 for 0 to ~1 s+, then `04 06 01` + `04 A5`, sometimes
  twice (3.3, 6.2).
- [ ] **Re-link bounds:** time the 0xA0 window over many switches. Does a `04 06 00` ever come?
- [ ] **DPI button ID 0x14:** *get button* for ID 0x14 (read-only).
- [x] **DPI colours on Maya X:** read and write work. Visible effect still unknown.
- [ ] **Events on active-profile writes:** inactive-profile writes emit none; active profile untested.
- [ ] **Macro size limit** (only once a safe test procedure exists).
- [ ] **Reset profile indexing** — do not test casually.

---

## 16. Changelog vs previous PROTOCOL.md

- One index convention (hidapi, report ID at `[0]`) for requests and responses. The old
  "hidapi note" claiming response offsets shift by +1 was wrong; old request layouts were in
  JS indices (+1 needed) while response layouts were already hidapi.
- `hidIndex` is a browser artefact, not a firmware variant; always 0 with hidapi. The real
  variant is `isNewProtocol`, set on every model.
- Status: only **0xA1** is success; < 0xA1 = re-read without resend, > 0xA1 = resend. The
  "accept 0xA0–0xAF" rule is withdrawn (HW observation kept, reinterpreted).
- Length byte counts bytes from `[7]` (reply size for reads), not "bytes 4 onwards".
- Target byte has three values (0, 1, 2), not two.
- Added category 0xB0 (bootloader) and the cat 0 op 0x00 system sub-commands (0xB0 enter BL,
  0xC0 factory reset).
- Command tables keyed on (category, opcode); removed the misfiled "write" rows and the
  0x0D/0x8D "reset profile" pair (0x8D is X/Y split; reset has no get).
- Profiles and DPI stages are **1-based** everywhere; profile count 3 (not 5), pending HW.
- Polling: added 0x20 = 2000 Hz, per-dongle option lists, Compx table difference.
- LOD: added nibble encoding (1.3/1.5/1.7) and sensor-dependent decode.
- Sleep: cat 0, seconds, u16 BE at `[8..9]`, sentinels, discrete value lists.
- Debounce: cat 0, range 0–15 ms. Angle tune: −30..+30.
- 0x8B = 1 means **Competition**, 0 = High-Speed; 0x93 is **20K FPS**, not generic tracking; added
  the 20K FPS dependency and auto-disable.
- Added: push events, interfaces/usage pages, lifecycle, sensor model 0x8F, glass mode,
  sensor offset, adaptive DPI, fast actuation, scroll bhop, lightness, paired VID/PID details,
  dependency table, blocklist, HW checklist.
- Firmware version 0.0.0.18 is a real version (latest 0.0.0.19); `[11..12]` = USB PID.
- EID is an edition/colourway ID, not an encryption ID.
- `commonDelay` is 15 ms, not 100 ms; no timeouts.
- Button function types replaced with the correct `vue` enum (old "Ka" list is VID 0x3554 only);
  added button IDs, data layouts, macro encoding/chunking, lighting body and modes.
- Firmware-update address is big-endian, not little-endian.
- "eS enum", flash-offset table and button "Ka" list moved under the VID 0x3554 section; removed
  long-range, 4K-dongle RGB, music and KBC entries (absent in 1.0.40).
- 2026-12-12 HW (M1 setters, profile 3 written and restored): set replies are full echoes; stale
  previous-command replies need a resend; DPI table length 2 + 4·N and zeroed hidden slots; firmware
  does not apply Y = X on split off; DPI colours work; sleep stored per profile; no High-Speed ↔
  8 kHz interlock; no events for inactive-profile writes; angle tune signed (−10 round-tripped).
