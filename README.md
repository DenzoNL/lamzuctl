# lamzuctl

A small, native configurator for Lamzu mice: a desktop app, a tray icon, a Stream Deck plugin and a CLI, all sharing one background agent, with no browser and no web driver.

![lamzuctl, dark theme](docs/screenshots/app-dark.png)

> **Unofficial.** Not affiliated with Lamzu. See the [disclaimer](#disclaimer).

## Features

- **Desktop app.** Profiles, DPI stages (values, X/Y split, LED colours), polling rate, lift-off distance, debounce, motion sync, angle snapping, ripple control, angle tune, sensor mode and sleep time. Changes are written as you make them and confirmed by reading them back, so there is no Save button. Ctrl+Z / Ctrl+Shift+Z undo and redo, and Ctrl+R re-reads the mouse. It shows only what the mouse reports, and a sleeping mouse shows its last known values read-only.
- **Tray icon.** Battery in the tooltip; double-click to open the app; right-click for a menu to switch profile or DPI stage, turn "Start at login" on or off, or quit. The menu and icon follow the Windows light/dark theme.
- **Stream Deck plugin.** Profile, DPI and Status keys, with an optional battery bar. Keys update from the mouse's own events and never poll.
- **CLI.** Read and write every setting from a terminal or script. Exit code 2 means the mouse is asleep.

## Screenshots

| Light theme | Tray menu |
|---|---|
| ![Main window, light theme](docs/screenshots/app-light.png) | ![Tray menu](docs/screenshots/tray-menu.png) |

| Editing a DPI stage | Mouse asleep |
|---|---|
| ![Editing a DPI stage inline](docs/screenshots/dpi-editing.png) | ![Mouse asleep: last known values, read-only](docs/screenshots/asleep.png) |

Stream Deck keys: profile and DPI with the battery bar, the Status key, a charging mouse, and a sleeping one.

![Stream Deck keys](docs/screenshots/stream-deck-keys.png)

The screenshots come from the simulated mouse (`lamzud --mock`). The Stream Deck keys are the plugin's own SVG key images, rendered outside Stream Deck.

## Installation

Windows 10 or 11 (the app needs DirectX 11). Downloads are on the [releases page](https://github.com/DenzoNL/lamzuctl/releases), with a `SHA256SUMS.txt` to check them against.

### Installer

`lamzuctl-<version>-setup.exe` installs the agent, the app and the CLI for your user account, without admin rights, into `%LOCALAPPDATA%\Programs\lamzuctl`. It adds a Start Menu shortcut, and two options (both on by default): start the agent at login, and add the folder to your PATH so `lamzuctl` works in a terminal. It starts the agent when it's done. Installing a newer version over it first stops the running agent and app; uninstall from Settings → Apps. Uninstalling keeps the logs in `%LOCALAPPDATA%\lamzuctl`.

The installer isn't code-signed yet, so Windows SmartScreen may warn about an unrecognised app: choose "More info", then "Run anyway".

### Portable zip

`lamzuctl-<version>-windows-x64.zip` holds the same three programs. Unzip them into one folder and run `lamzud.exe` (tray icon) or `lamzu-app.exe` (the app, which starts the agent). To start the agent at login, tick "Start at login" in the tray menu.

### Stream Deck plugin download

`lamzuctl-streamdeck-<version>.streamDeckPlugin` is a separate download: double-click it to install it. It needs the agent from the installer or the zip (see [Stream Deck plugin](#stream-deck-plugin) for where it looks).

### Build from source

Requirements: Rust 1.92 or newer (`lamzud` needs 1.92 for `tray-icon`; the rest of the workspace builds with 1.89).

```powershell
git clone https://github.com/DenzoNL/lamzuctl
cd lamzuctl
cargo build --release -p lamzud -p lamzu-app -p lamzuctl
```

This builds three binaries in `target\release\`:

| Binary | What it is |
|---|---|
| `lamzud.exe` | The background agent: owns the mouse, shows the tray icon |
| `lamzu-app.exe` | The desktop app |
| `lamzuctl.exe` | The CLI |

Keep `lamzud.exe` and `lamzu-app.exe` in the same folder: the app starts the agent from next to itself when the agent isn't running, and double-clicking the tray icon starts the app the same way. The app is about 17 MB because it bundles its GPU UI toolkit; the agent is under 1 MB.

`.\scripts\package.ps1` builds the installer, the zip and the plugin into `dist\` (it installs `cargo-packager` if needed).

### Stream Deck plugin

The plugin needs `lamzud`. It never opens the mouse itself.

```powershell
.\build-plugin.ps1          # release build; -Debug for a debug build
```

This creates `io.github.denzonl.lamzuctl.streamDeckPlugin`. Double-click it to install it, then find the "Lamzu" category in the Stream Deck action list. The plugin does not contain `lamzud`.

When the agent isn't running, keys show "lamzuctl" with a warning sign. Pressing one starts `lamzud`, looking for it in this order:

1. the `LAMZUD_PATH` environment variable
2. the install folder set in the key's settings
3. `%LOCALAPPDATA%\Programs\lamzuctl`
4. `PATH`

If it can't be found, the press opens the releases page. Keys showing "Update lamzuctl" mean the agent and plugin speak different protocol versions. Keys created with plugin 1.x ("Mouse Control") keep working.

## Usage

### App and tray

Run `lamzud.exe` (or just `lamzu-app.exe`, which starts it). The tray icon stays when the app is closed; double-click it to open the app again. "Quit" in the tray menu (or `lamzuctl agent stop`) stops the agent, and an open app then waits for you to start it again instead of restarting it. The app's profile bar is the mouse's active profile: selecting profile 3 makes it active on the mouse.

### Stream Deck

1. Drag a Profile, DPI or Status action to a key.
2. Profile: "Cycle profiles" (tick the ones to cycle through; none means all) or "Switch to profile".
3. DPI: "Cycle stages", "Switch to stage", "Next stage" or "Previous stage".
4. Optional: tick "Show as background bar" for a battery indicator.

A sleeping mouse dims the keys and shows "asleep"; they update as soon as it wakes.

### CLI

`lamzuctl` uses the running agent when there is one, and otherwise opens the mouse directly. With no command it runs `info`. (Output below is from the simulated mouse.)

```console
> lamzuctl info
 Device        Simulated Maya X
 Firmware      0.0.0.18 (dongle 0.0.0.18)
 Profile       1 of 3
 Polling Rate  1000 Hz
 Battery       100%

 Stage  DPI
 1      400
 2      800   [active]
 3      1600
...

> lamzuctl set dpi 1600                  # switch to the stage set to 1600 DPI (or: set dpi 3)
DPI stage set to 3 (1600 DPI)

> lamzuctl set dpi-stages 400,800,1600,3200
DPI stages: 400, 800, 1600, 3200 (profile 1)

> lamzuctl set polling-rate 4000
Polling Rate: 4000 Hz (profile 1)

> lamzuctl set --profile 3 motion-sync off   # write to another profile without switching to it
Motion Sync: Off (profile 3)

> lamzuctl set profile 2
Profile set to 2

> lamzuctl get battery
Battery: 100%
```

Other commands: `list`, `profiles`, `agent status` and `agent stop`. `get` and `set` also cover `lod`, `debounce`, `motion-sync`, `angle-snap`, `angle-tune`, `ripple`, `performance-mode`, `20k-fps`, `xy-split` and `sleep`, and `set` has `dpi-color`, `dpi-count` and `dpi-value`. `lamzuctl --help` and `lamzuctl set --help` list them all. Every `set` is read back from the mouse before it reports success.

| Option / variable | Effect |
|---|---|
| `--device <D>` | Pick a device: index from `list`, a name substring, or a PID such as `001c` |
| `--direct` | Open the mouse directly even when the agent is running |
| `LAMZUCTL_AGENT_ONLY=1` | Never fall back to direct access |
| `LAMZU_TRACE=1` | Print every HID command's status bytes to stderr (direct access) |

| Exit code | Meaning |
|---|---|
| 0 | Success |
| 1 | Error (no device, invalid argument, HID failure, …) |
| 2 | Mouse not responding: asleep, off or out of range. The receiver still answers, but only with "not ready" (status 0xA0). |

## How it works

```
 lamzu-app ──┐
 Stream Deck ┼── named pipe, JSON-RPC ──▶  lamzud  ──── HID ────▶  receiver / mouse
 lamzuctl ───┘   \\.\pipe\lamzuctl-<SID>   (tray)   ◀── events ──
                                              ▲
 lamzuctl --direct ─────────── HID (fallback, with a file lock) ─┘
```

`lamzud` is a per-user background process (no service, no admin rights) that also draws the tray icon. It is the only thing that talks to the mouse in normal use. The app, the Stream Deck plugin and the CLI go through it over a named pipe that only the current user can open, speaking newline-delimited JSON-RPC.

Why an agent:

- **Nothing fights over the mouse.** Without it, the app and the Stream Deck plugin would each poll the mouse, and their requests would interleave on the same HID interface. With one owner, every transaction is serialised in one place, and every client sees the same state.
- **It's event-driven.** The mouse pushes events (DPI button, battery, sleep and wake, link) on a second HID interface. The agent applies them to its state and pushes the new state to subscribed clients, so a DPI change on the mouse shows in the app, the tray and on the Stream Deck at once. There is no polling loop, only a health read every two minutes.
- **It's small.** No GPU context, no window. The app is a separate process that can be closed, crash or be upgraded without the tray or the Stream Deck losing state.

See [docs/FOOTPRINT.md](docs/FOOTPRINT.md) for measured resource use.

### Workspace

| Crate | Purpose |
|---|---|
| `lamzu-core` | HID protocol, device discovery, per-model capability table, simulated mouse |
| `lamzu-ipc` | IPC messages and client; the protocol's single source of truth |
| `lamzud` | Agent: device worker, event listener, IPC server, tray icon |
| `lamzu-app` | Desktop app (gpui, via gpui-kit); IPC client only |
| `lamzu-streamdeck` | Stream Deck plugin; IPC client only |
| `lamzuctl` | CLI; IPC client with direct-HID fallback |

## Supported devices

Tested: **Lamzu Maya X** (original, PID `0x001C`) with the 8K dongle.

`lamzu-core` has capability entries for other Lamzu models (VIDs `0x373E` and `0x37B0`), derived from the official web app's model list, but none of them has been tried on hardware. The original Atlantis (VID `0x3554`) uses a different protocol and is not supported.

Have another Lamzu mouse? See [Adding a mouse](docs/ADDING_A_MOUSE.md): how to capture its IDs, run the read-only probe and test safely.

## Platform status

| Platform | Status |
|---|---|
| Windows 10/11 | Tested and used daily |
| Linux | Build it yourself: see [packaging/linux](packaging/linux/README.md) (build deps, udev rule, autostart). CI compiles and tests it on every push, but it has never been run against a real mouse. No Stream Deck plugin. |
| macOS | Designed for, but never compiled; the agent's tray loop isn't written yet |

Known issue on Windows: the title bar follows the OS theme even when the app's theme is pinned.

## Development

```powershell
cargo test --workspace --all-features
```

Tests never touch real hardware: they use the simulated mouse, and the Stream Deck plugin's integration tests start `lamzud --mock` on a private pipe.

To work on the UI without a mouse, run a simulated agent on its own pipe and point the app at it:

```powershell
$env:LAMZU_IPC_ENDPOINT = '\\.\pipe\lamzuctl-dev'
cargo run -p lamzud -- --mock
# in another terminal, with the same LAMZU_IPC_ENDPOINT:
$env:LAMZU_NO_SPAWN = '1'; $env:LAMZU_THEME = 'dark'
cargo run -p lamzu-app
```

`--mock` scenarios: `LAMZU_MOCK_SLEEP_AFTER_S=n` (falls asleep after n seconds), `LAMZU_MOCK_ABSENT=1` (no device), `LAMZU_MOCK_WRITE_DELAY_MS=n` (slow writes), `LAMZU_MOCK_REJECT_WRITES=1` (every write fails its read-back), `LAMZU_MOCK_QUIET=1` (no simulated battery drain or DPI presses). `lamzu-app --gallery` shows every UI component in every state.

Logs: the agent writes `%LOCALAPPDATA%\lamzuctl\logs\lamzud.log` (`lamzud --verbose` also logs to stderr), and the Stream Deck plugin writes `%TEMP%\lamzu-streamdeck.log`.

## Contributing

Bug reports and pull requests are welcome via [GitHub Issues](https://github.com/DenzoNL/lamzuctl/issues). Useful reading:

- [PROTOCOL.md](PROTOCOL.md): the reverse-engineered HID protocol, with what was verified on hardware
- [docs/SPEC.md](docs/SPEC.md): product spec, architecture, IPC protocol and milestones
- [docs/ADDING_A_MOUSE.md](docs/ADDING_A_MOUSE.md): supporting a new model

If you test on real hardware, write only to a spare profile, and read it back and restore it afterwards.

## Disclaimer

> **This is unofficial, community-developed software.**
>
> - This project is **not affiliated with, endorsed by, or associated with Lamzu** in any way
> - This software interacts with your mouse hardware through reverse-engineered HID protocols
> - **Use at your own risk**: while care has been taken to ensure safety, unintended bugs could potentially affect your device
> - The authors are **not liable for any damages** resulting from the use of this software
> - This project was developed with AI assistance (Claude)
>
> By using this software, you acknowledge and accept these terms.

## License

[MIT](LICENSE)

---

*This is a hobby project with no guaranteed support or updates.*
