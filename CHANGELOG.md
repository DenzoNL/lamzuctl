# Changelog

All notable changes to lamzuctl are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html). The release
workflow takes each GitHub release's notes from the section for its version.

## [0.2.0] - 2026-12-12

The first release with prebuilt Windows binaries. lamzuctl is now a
background agent with a tray icon, a desktop app, a Stream Deck plugin and a
CLI, all sharing one connection to the mouse.

### Added

- **Background agent (`lamzud`)** with a tray icon. It is the only process
  that talks to the mouse; the app, the Stream Deck plugin and the CLI go
  through it over a per-user named pipe. It reacts to the mouse's own events
  (DPI button, battery, sleep and wake) instead of polling. The tray shows
  the battery in its tooltip, switches profile and DPI stage from its
  right-click menu, opens the app on a double click, has a "Start at login"
  toggle, and follows the Windows light/dark theme.
- **Desktop app** (`lamzu-app`): profiles, DPI stages (values, X/Y split,
  LED colours), polling rate, lift-off distance, debounce, motion sync,
  angle snapping, ripple control, angle tune, sensor mode and sleep time.
  Changes are written as you make them and confirmed by reading them back.
  Undo and redo (Ctrl+Z / Ctrl+Shift+Z), Ctrl+R to re-read the mouse, and a
  read-only view of the last known values while the mouse sleeps. It starts
  the agent if it isn't running.
- **Windows installer** (per-user, no admin rights) with the agent, the app
  and the CLI, plus a portable zip. It can start the agent at login and add
  `lamzuctl` to your PATH (both on by default), and an upgrade or uninstall
  stops only the copies running from the install folder.
- `lamzuctl agent stop`, and tray Quit, shut the agent down cleanly: an open
  app shows "Start agent" instead of restarting it.
- **CLI setters for every setting**, `--profile` to write another profile
  without switching to it, and `get sleep`. Every `set` is read back from the
  mouse before it reports success. Exit code 2 means the mouse is asleep.
- An application icon for the app and the agent.
- More Lamzu models in the device database (VIDs 0x373E and 0x37B0, from the
  official web app's model list). Only the Maya X has been tried on hardware.
- `docs/ADDING_A_MOUSE.md`: how to capture a new model's IDs, probe it
  read-only and test it safely.

### Changed

- **Stream Deck plugin 2.x** is a thin client of the agent and **requires
  `lamzud`** (from the installer or the zip); it no longer opens the mouse
  itself. New Profile, DPI and Status keys with an optional battery bar; keys
  update from the mouse's events and never poll. A key press starts the agent
  when it isn't running. Quick presses build on the pending value, so a cycle
  goes 1 → 2 → 1 without skipping. Keys from plugin 1.x keep working.
- **The CLI uses the agent** when it is running, and otherwise opens the
  mouse directly (`--direct` forces direct access, `LAMZUCTL_AGENT_ONLY=1`
  forbids it).
- Smaller and quieter: release builds are size-optimised (the app went from
  31 to 17 MB), the agent idles at about 2 MB private memory with a handful
  of wakeups a minute, and the plugin no longer runs a timer
  (`docs/FOOTPRINT.md`).

### Fixed

- Protocol re-audit against the official web app: status bytes follow the
  official state machine, replies must echo the command's category and
  opcode (stale replies are rejected), lift-off distance and sleep time
  decode correctly, three profiles, DPI stage limits and setting dependency
  rules are enforced, and the 2000 Hz polling rate decodes.
- A sleeping wireless mouse is detected reliably (persistent "not ready"
  replies) instead of returning zeroed values.
- Switching profile no longer reports the mouse as asleep or fails: the
  agent rides out the radio re-link that follows a profile switch.
- Dangerous commands (bootloader entry, factory and profile reset, dongle ID
  rewrite) are blocked in the library, and bootloader-mode devices are never
  opened, including 0x37B0 bootloader IDs outside the 0xB0xx range.
- Stream Deck plugin crashes on a sleeping or missing mouse.

### Removed

- The old egui GUI (replaced by the desktop app).
