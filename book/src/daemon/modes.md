# Modes

The daemon is mode-driven: exactly one mode flag selects the action, all
other options configure it. `--record` is ambiguous by design — alone it
is a mode of its own; next to `--live`/`--replay` it is a modifier.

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
| `--gui` | ✓ | Daemon-embedded GTK fullscreen visualization, feature-gated `gui` ([GUI](../gui.md)) |
| `--list` | – | Enumerate `/dev/input/event*` with vendor:product IDs |
| `--analyze <rec.jsonl>` | – | Offline reports: utilization, deviations, tolerances, flappy, collisions, score sweep, ML baseline |
| `--similarity <profiles-dir>` | – | Profile-collision surface analysis; `--similarity-json <file>` exports |
| `--export-dataset <rec.jsonl>` | – | Labeled candidate features → `<stem>.dataset.jsonl` |
| `--convert-device <in.evtest> --to <p\|file>` | – | Re-emit a recording in another `DeviceProfile`'s raw space |

Device-less modes (`--analyze`, `--similarity`, `--export-dataset`,
`--convert-device`, `--list`) never touch `/dev/input`. `--live`,
`--record`, `--filter`, `--train` auto-detect the touchscreen when
`--device` is omitted; `--gui` requires an explicit `--device`.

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
