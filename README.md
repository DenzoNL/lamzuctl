# lamzuctl

A command-line tool and Stream Deck plugin for controlling Lamzu gaming mice on Windows.

## Disclaimer

> **This is unofficial, community-developed software.**
>
> - This project is **not affiliated with, endorsed by, or associated with Lamzu** in any way
> - This software interacts with your mouse hardware through reverse-engineered HID protocols
> - **Use at your own risk** — while care has been taken to ensure safety, unintended bugs could potentially affect your device
> - The authors are **not liable for any damages** resulting from the use of this software
> - This project was developed with AI assistance (Claude)
>
> By using this software, you acknowledge and accept these terms.

## Features

### Command-Line Tool (`lamzuctl`)
- View and switch between profiles (1-3)
- View and change DPI stages
- Configure DPI values per stage
- Monitor battery level and charging status
- List connected Lamzu devices

### Stream Deck Plugin
- **Profile** — Switch to a profile, or cycle through selected profiles
- **DPI** — Switch to a DPI stage, cycle stages, or step up/down
- **Status** — Battery level (as a bar) and current DPI
- **Battery Bar** — Optional battery indicator as the background of Profile/DPI keys
- Keys update instantly from the mouse's own events; nothing polls

The plugin is a thin client of the lamzuctl agent (`lamzud`), which owns the
mouse. **It requires lamzud to be installed**; see below.

## Supported Devices

Currently tested with:
- Lamzu Maya X (with 8K dongle)

Other Lamzu mice may work but are untested.

## Installation

### Stream Deck Plugin

1. Install lamzuctl (including the `lamzud` agent) from [Releases](https://github.com/DenzoNL/lamzuctl/releases)
2. Download the latest `.streamDeckPlugin` file from the same page
3. Double-click to install via Stream Deck
4. Find the "Lamzu" category in the Stream Deck action list

Plugin 2.x talks only to `lamzud`; it never opens the mouse itself. If the
agent isn't running, keys show "lamzuctl" with a warning sign; pressing one
starts `lamzud` (looked up via the `LAMZUD_PATH` environment variable, the
install folder set in the key's settings, `%LOCALAPPDATA%\Programs\lamzuctl`,
then `PATH`) or, if it can't be found, opens the releases page. Keys showing
"Update lamzuctl" mean the agent and plugin speak different protocol
versions. Keys created with plugin 1.x ("Mouse Control") keep working.

### Command-Line Tool

Download the pre-built binary from [Releases](https://github.com/DenzoNL/lamzuctl/releases) or build from source.

## Usage

### CLI Examples

```bash
# List connected devices
lamzuctl list

# Show device info (profile, polling rate, DPI, battery, sensor settings)
lamzuctl info

# List all profiles
lamzuctl profiles

# Switch to profile 2
lamzuctl set profile 2

# Set DPI stage 3 on the current profile
lamzuctl set dpi 3

# Switch to whichever stage is set to 1600 DPI
lamzuctl set dpi 1600

# Show battery level
lamzuctl get battery

# Target a specific device (index from `list`, name substring, or PID)
lamzuctl --device dongle info

# Check whether the mouse is awake (see exit codes below)
lamzuctl get status
```

### Exit codes

| Code | Meaning |
|------|---------|
| 0 | Success |
| 1 | Error (no device, invalid argument, HID failure, ...) |
| 2 | Mouse not responding — asleep, powered off, or out of range. The dongle still answers in this state, but only with a "not ready" status (0xA0) and no data, so it is reported separately instead of as an error or as "Battery: 0%". |

### Stream Deck

1. Drag a Profile, DPI or Status action to a key
2. Profile: choose "Cycle profiles" (check the ones to cycle through; none = all) or
   "Switch to profile"
3. DPI: choose "Cycle stages", "Switch to stage", "Next stage" or "Previous stage"
4. Optional: enable "Show as background bar" for a battery indicator

## Building from Source

### Requirements

- Rust 1.89+
- Windows 10+

### Build

The repository is a Cargo workspace:

| Crate | Path | Output |
|-------|------|--------|
| `lamzu-core` | `crates/lamzu-core` | Library: HID protocol, device discovery, device database |
| `lamzuctl` | `crates/lamzuctl` | `lamzuctl` CLI binary |
| `lamzu-streamdeck` | `crates/lamzu-streamdeck` | `lamzu-streamdeck` plugin binary, an IPC client of `lamzud` (assets in `crates/lamzu-streamdeck/assets`) |

```bash
# CLI only
cargo build --release -p lamzuctl

# Stream Deck plugin binary
cargo build --release -p lamzu-streamdeck

# Package Stream Deck plugin (release build; pass -Debug for a debug build)
.\build-plugin.ps1

# Run tests
cargo test --workspace --all-features
```

The packaged plugin will be created as `io.github.denzonl.lamzuctl.streamDeckPlugin`.
It does not contain `lamzud`; install that separately.

The plugin's integration tests start `lamzud --mock` on a private pipe (they
build it with a nested `cargo build` into the test target directory, or use
`LAMZUD_TEST_BIN`), so they never touch a running agent or a real mouse.

## Tracing HID status bytes

Set `LAMZU_TRACE=1` to print every command's device/category/opcode, the
status bytes read back and the outcome to stderr, e.g.
`LAMZU_TRACE=1 lamzuctl info` (PowerShell: `$env:LAMZU_TRACE=1; lamzuctl info`).
All `get`/`info`/`profiles` commands are read-only.

## Troubleshooting the Stream Deck plugin

The plugin logs to `%TEMP%\lamzu-streamdeck.log` (rotated to `.log.old` at 1 MB).

- **Keys show "lamzuctl" with a warning sign**: the `lamzud` agent isn't running. Press the key
  to start it; the plugin reconnects on its own (retrying every 1 to 30 seconds).
- **Keys show "Update lamzuctl"**: the agent is older or newer than the plugin understands.
- **Keys are dimmed with "asleep"**: the receiver is connected but the mouse is asleep, off, or
  out of range. Move the mouse; the keys update as soon as it wakes.
- **Keys show "no mouse"**: the agent found no Lamzu receiver or cable.
- The agent logs to `%LOCALAPPDATA%\lamzuctl\logs\lamzud.log`.

## Technical Notes

- The HID protocol was reverse-engineered for interoperability purposes
- The Stream Deck plugin never polls: it subscribes to the agent's state notifications and tells
  the agent whether any of its keys are visible
- Device communication uses HID feature reports on the control interface
- A wireless receiver answers requests even when the mouse is asleep, but keeps reporting "not ready" (status 0xA0);
  the library reports this as `lamzu_core::Error::MouseAsleep`

## Reporting Issues

Please report bugs and issues via [GitHub Issues](https://github.com/DenzoNL/lamzuctl/issues).

For security vulnerabilities, please open a GitHub issue or contact the maintainer directly.

## License

[MIT](LICENSE)

---

*This is a hobby project with no guaranteed support or updates.*
