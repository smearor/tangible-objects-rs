# Modes

The daemon is mode-driven: exactly one mode flag selects the action, all
other options configure it. Two flags bend that rule: `--record` —
alone it is a mode of its own, next to `--live`/`--replay` a modifier —
and `--gui`, which combines with `--filter` into the full setup
(suppression proxy + visualization in the same device loop).

```bash
tangible-objects --<mode> [options]
```

## Mode table

| Mode | Device? | What it does |
|------|---------|--------------|
| `--live` | ✓ | Live detection from an evdev device; console line per frame |
| `--record <base>` | ✓ | Live + recording: `<base>.jsonl` frames + `<base>.evtest` raw stream |
| `--replay --file <evtest>` | – | Deterministic replay of a `.evtest` artifact (hardware-free); combine with `--record` to re-record |
| `--filter` | ✓ | Filter proxy: `EVIOCGRAB` + uinput clone, tangibles suppressed ([Filter Proxy](../proxy.md)); `--record` modifier records both sides |
| `--train --name <n>` | ✓ | Capture a figure's pin geometry into `profiles/<n>.toml` |
| `--gui` | ✓ | Daemon-embedded GTK fullscreen visualization, feature-gated `gui` ([GUI](../gui.md)); combinable with `--filter` — the device loop then also owns grab + uinput suppression |
| `--list` | – | Enumerate `/dev/input/event*` with vendor:product IDs |
| `--analyze <rec.jsonl>` | – | Offline reports: utilization, deviations, tolerances, flappy, collisions, score sweep, ML baseline |
| `--similarity <profiles-dir>` | – | Profile-collision surface analysis; `--similarity-json <file>` exports |
| `--export-dataset <rec.jsonl>` | – | Labeled candidate features → `<stem>.dataset.jsonl` |
| `--convert-device <in.evtest> --to <p\|file>` | – | Re-emit a recording in another `DeviceProfile`'s raw space |

Device-less modes (`--analyze`, `--similarity`, `--export-dataset`,
`--convert-device`, `--list`) never touch `/dev/input`. `--live`,
`--record`, `--filter`, `--train` and `--gui` auto-detect the
touchscreen when `--device` is omitted.

## During a session

- **stdin** (`--record`): type a label + Enter to tag subsequent frames;
  empty line / `q` stops cleanly.
- **Console** (`--live`/`--filter`): one line per frame —
  `Frame N | touches | figures | suppressed | forwarded`.

## Mode-specific flags

| Option | Value | Mode | Notes |
|--------|-------|------|-------|
| `--name <n>` | string | `--train` | figure name for the captured profile |
| `--tolerance <mm>` | f64 | `--train` | training capture gate (default 30.0) |
| `--record-label <s>` | string | `--record` | initial ground-truth label |
| `--file <evtest>` | path | `--replay` | the artifact to replay |
| `--to <p\|file.toml>` | name or path | `--convert-device` | target profile |
| `--profiles <dir>` | dir | all detection modes | pattern registry |
| `--device-profiles <dir>` | dir | all | extra device profiles |
| `--headless` | flag | `--gui` | window starts hidden; `set_gui_visible` (GraphQL/D-Bus/MCP) toggles it — used by the packaged service |

## Filter & tracking tuning

| Option | Value | Notes |
|--------|-------|-------|
| `--legacy <auto\|always\|never>` | enum | `BTN_TOUCH`/`ABS_X/Y` policy ([Suppression](../proxy/suppression.md)) |
| `--stability-frames <n>` | u64 | suppression gate, default 2 (gated/guarded) |
| `--filter-mode <mode>` | `FilterMode` | initial suppression policy |
| `--completion-mode <match\|exact>` | enum | missing-pin claim mode (default `match`) |
| `--completion-radius <f>` | f64 | × tolerance (default 2.0) |
| `--completion-max-missing <1\|2>` | u32 | pins completion may synthesize (default 1) |
| `--completion-no-persist` | flag | claimed slots stay unbound |
| `--affinity-factor <f>` | f64 | slot-affinity weight (`1.0` = off) |
| `--smoothing-alpha <a>` | f64 | pose EMA (default 0.6, `0` = off) |

Overrides for `~/.config/tangible-objects/completion.toml` —
[Tracking](../tangibles/tracking.md).

## Config file

Option values can come from
`~/.config/tangible-objects/config.toml` (or `--config <file>`) —
keys spell like the long flags, CLI flags always win:

```toml
device = "/dev/input/event2"
edge-filter-mm = 5
completion-radius = 2.0
completion-max-missing = 1
display-rotation = 90
background-alpha = 0
touch-passthrough = true
graphql-listen = "0.0.0.0:8080"
mcp-listen = "192.168.178.81:8090"
dbus = true
legacy = "auto"
filter-mode = "guarded"
```

Option flags are valid keys — unknown keys are rejected, so typos
surface. Mode selectors and mode inputs (`--filter`, `--gui`,
`--file`, `--name`, `--to`, `--record`, …) stay on the command
line — the file only covers the knobs. Precedence:
**flag > `config.toml` > `completion.toml`/built-in default.**
