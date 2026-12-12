# Instructions for coding agents

lamzuctl is an unofficial configurator for Lamzu mice: a Rust workspace with a protocol library,
a background agent, a CLI, a GUI and a Stream Deck plugin. The owner's mouse (a Maya X with its
8K dongle, 373E:001E) is usually plugged in and in daily use. Treat it as someone else's
property: you can damage it with commands this library can send.

## Read first

- `PROTOCOL.md`: the HID protocol. Covers the evidence tags [HW]/[SRC]/[INF], the §13
  blocklist and the §15 hardware checklist.
- `docs/SPEC.md`: product and architecture decisions (`[decided]` / `[open]`).
- `docs/ADDING_A_MOUSE.md`: supporting another model, read-only probing, and the safe write
  procedure.

## Workspace

| Crate | Role |
|---|---|
| `crates/lamzu-core` | protocol, HID transport, discovery, device database (`device_db.rs`), rules, fake mouse (feature `fake-device`), examples `dump`, `listen`, `interfaces` |
| `crates/lamzu-ipc` | IPC message types and client (newline-delimited JSON-RPC over a named pipe / Unix socket) |
| `crates/lamzud` | background agent: owns the device, tray icon, IPC server. `--mock` serves the fake mouse |
| `crates/lamzuctl` | CLI. Uses the agent when it's running, otherwise direct HID |
| `crates/lamzu-app` | gpui GUI, an IPC client only |
| `crates/lamzu-streamdeck` | Stream Deck plugin, an IPC client only (`build-plugin.ps1` packages it) |

## Build, test, lint

```powershell
cargo build --workspace
cargo test --workspace --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
```

- `cargo test -p lamzu-core --all-features` is fast. Building `lamzu-app` pulls in
  gpui (about 750 crates) and takes minutes from clean.
- `scripts/package.ps1` builds the release artifacts into `dist\` (installer, zip, plugin,
  checksums). Never run the installer or uninstaller on the owner's machine: it stops their
  agent and replaces their install in `%LOCALAPPDATA%\Programs\lamzuctl`.
- Workspace lints: `unsafe_code = "forbid"`. `lamzud` needs Rust 1.92; the rest needs 1.89.
- Tests never touch hardware. Agent and plugin tests start their own agent on a private pipe.

## Hardware safety rules

1. **Ask the human before any write to a real mouse**, every session. Reads are fine:
   `lamzuctl list/info/profiles/get`, and the `dump`, `listen` and `interfaces` examples.
2. **Never write to a profile the owner uses.** Use profile 3 or another spare profile they
   name. Snapshot with `dump` first, write one setting, read back, restore, then `dump` again
   and confirm nothing changed (`docs/ADDING_A_MOUSE.md` §5).
3. **Never send anything on the PROTOCOL.md §13 blocklist:** bootloader entry or factory reset
   (cat 0x00 op 0x00), profile reset (cat 0x00 op 0x0D), dongle VID/PID rewrite (cat 0x00 op
   0x10), and anything in category 0xB0. Never weaken `check_command_allowed` or extend
   `ALLOWED_WRITES` in `crates/lamzu-core/src/protocol.rs` without explicit approval. Never
   open a bootloader-mode device.
4. **Prefer the fake mouse.** Run your own agent on a private endpoint so you never reach the
   owner's agent or mouse:

   ```powershell
   $env:LAMZU_IPC_ENDPOINT = "lamzu-test-$PID"; cargo run -p lamzud -- --mock
   $env:LAMZU_IPC_ENDPOINT = "lamzu-test-<same>"; $env:LAMZUCTL_AGENT_ONLY = 1; cargo run -p lamzuctl -- info
   ```

   `LAMZUCTL_AGENT_ONLY=1` stops the CLI from falling back to the real device. `LAMZU_MOCK_*`
   variables (see `crates/lamzud/src/main.rs`) simulate slow writes, rejected writes, sleep or
   absence.
5. **Leave the owner's running `lamzud` alone.** Don't connect to the default endpoint, don't
   kill it, and don't kill processes you didn't start. Stop your own mock agents when you're
   done.
6. **If the mouse stops answering** (persistent status 0xA0, CLI exit code 2), it's asleep. Ask
   the human to move it. Don't try other commands.
7. **Tag every protocol claim** you add to PROTOCOL.md with [HW] (model, connection, date),
   [SRC] or [INF]. Don't upgrade [INF] to [HW] without a capture.

`LAMZU_TRACE=1` logs every command's status bytes to stderr, which helps when reading
hardware output.

## Commits

- Subject line: `<area>: <imperative summary>`. Areas include `lamzu-core`, `lamzud`,
  `lamzu-app`, `lamzu-streamdeck`, `lamzuctl`, `Docs`, `Spec` and `Mock`.
- Work on a branch, not `master`. Feature branches are merged with
  `Merge <branch>: <summary>`.
- Only commit or push when asked. Never commit secrets or `.claude/settings.local.json`.
