---
name: New mouse report
about: Report how lamzuctl works with a Lamzu model or connection that isn't verified yet
title: "Mouse report: <model> (<wired / 1K / 8K dongle>)"
labels: new-mouse
---

<!--
See docs/ADDING_A_MOUSE.md first. Everything up to "Writes" is read-only.
Only write to a spare profile you can restore, and never send anything on the
PROTOCOL.md §13 blocklist.
-->

### Mouse
- Model (as sold):
- Connection(s) tested: wired / 1K dongle / 8K dongle
- VID:PID per connection (from `lamzuctl list`):
- Firmware (`lamzuctl get firmware`): mouse … / dongle …
- OS:
- lamzuctl commit:

### Interfaces
Output of `cargo run -p lamzu-core --example interfaces` (paths may be trimmed):

```
```

### Read-only results (level 2)
- `lamzuctl --direct info` output:
- `LAMZU_TRACE=1` lines with anything other than `status=[A1] -> ready`:
- `dump` of one profile (raw lines + summary):
- Do the values match the official web app for the same profile? yes / no (which differ):

### Events (level 4)
`listen` output for: DPI button, cable plug/unplug, sleep/wake, profile button (if any):

```
```

### Writes (level 3), only on a spare profile
- Profile used:
- Settings written, read back, restored:
- Before/after `dump` of the profile identical? yes / no:
- Anything unexpected (status bytes, echoes, events, re-links):

### Not tested / open questions
