# lamzuctl on Linux

> **Untested.** Releases are Windows-only. CI proves that the workspace
> compiles and its tests pass on Ubuntu, but nobody has run the agent, the
> tray or the app against a real mouse on Linux yet. Reports welcome.

The Stream Deck plugin is Windows-only (there is no Stream Deck software for
Linux). Everything else builds: the agent `lamzud` (KSNI tray), the app
`lamzu-app` and the CLI `lamzuctl`.

## Build dependencies (Arch)

```sh
sudo pacman -S --needed base-devel rustup fontconfig freetype2 libxkbcommon libxkbcommon-x11 libxcb
rustup default stable    # Rust 1.92 or newer
```

What links against what:

| Package | Needed by |
|---|---|
| `systemd-libs` (libudev, always installed) | hidapi's hidraw backend |
| `fontconfig`, `freetype2` | the app's font loading |
| `libxkbcommon`, `libxkbcommon-x11` | the app's keyboard handling |
| `libxcb` | the app's X11 backend |

At run time the app also needs a GPU driver with Vulkan
(`vulkan-icd-loader` plus `vulkan-radeon`, `vulkan-intel` or
`nvidia-utils`), and `wayland` for Wayland sessions; these are loaded with
`dlopen`, so they aren't needed to build. The tray needs a D-Bus session
bus (always there in a desktop session).

## Build

```sh
cargo build --release -p lamzud -p lamzu-app -p lamzuctl
install -Dm755 -t ~/.local/bin target/release/{lamzud,lamzu-app,lamzuctl}
```

Keep `lamzud` and `lamzu-app` in the same directory: the app starts the
agent from next to itself, and the tray's "Open lamzuctl…" starts the app
the same way.

## Device access (udev)

Without this rule only root can open the mouse:

```sh
sudo install -Dm644 packaging/linux/70-lamzu.rules /etc/udev/rules.d/70-lamzu.rules
sudo udevadm control --reload
sudo udevadm trigger --subsystem-match=hidraw   # or unplug and replug the receiver
```

It tags the hidraw nodes of VIDs 0x373E and 0x37B0 with `uaccess`, which
gives the user of the active local session access.

## Start the agent with Hyprland

Add to your Hyprland config (on Omarchy, `~/.config/hypr/autostart.conf`):

```ini
exec-once = ~/.local/bin/lamzud
```

The tray icon is a StatusNotifierItem, so it needs an SNI host: waybar's
`tray` module (Omarchy's waybar has one), or any other SNI-aware bar. Without
a host the agent still runs and serves the app and the CLI; without a D-Bus
session bus it runs with no tray at all.

## Files

| What | Where |
|---|---|
| IPC socket | `$XDG_RUNTIME_DIR/lamzuctl.sock` (mode 0600) |
| Instance lock | `$XDG_RUNTIME_DIR/lamzud.lock` |
| Agent log | `$XDG_STATE_HOME/lamzuctl/logs/lamzud.log` (default `~/.local/state/…`) |

`lamzud --verbose` also logs to stderr. `lamzuctl agent status` checks that
the CLI can reach the agent.
