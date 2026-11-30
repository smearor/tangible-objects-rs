# Recording

`--record <base>` writes two artifacts next to each other — a typed
frame journal for analysis and the raw evdev stream for bit-exact
replay.

| Artifact | Content | Written by |
|----------|---------|------------|
| `<base>.jsonl` | one `FrameRecord` per non-empty `SYN_REPORT` frame | `FrameRecorder` |
| `<base>.evtest` | every `RawEvent` in `evtest` text format + calibration header | `RawRecorder` |

## Pipeline

```mermaid
flowchart LR
    subgraph Engine["engine + daemon"]
        EV["RawEvent stream"] --> EF["EngineFrame<br/>touches · matches · candidates"]
    end

    EV --> RR["RawRecorder"]
    EF -->|"record_frame<br/>(diagnostics on)"| FR["FrameRecorder"]

    FR --> J["&lt;base&gt;.jsonl<br/>FrameRecord v1"]
    RR --> E["&lt;base&gt;.evtest<br/>raw stream + header"]

    J --> AN["--analyze<br/>analysis::Recording"]
    E --> REPLAY["--replay<br/>deterministic round-trip"]
```

## `<base>.jsonl` — frame journal

JSON Lines — one complete `FrameRecord` per line, append-only within a
session, crash-safe at line granularity. Only **non-empty** frames
write a line (touches or tracked tangibles present), leaving gaps in
`frame` — the counter still counts every `SYN_REPORT` so numbering
stays aligned with the raw stream.

```json
{
  "v": 1, "frame": 1024, "timestamp_ms": 8534, "label": "TestFigur-4P",
  "touches": [{ "slot": 0, "tracking_id": 41, "x": 12.4, "y": 33.1 }],
  "candidates": [{ "pattern_name": "TestFigur-4P", "matched": true,
                   "deviations": [0.6, 0.1, 0.1], "tolerances": [3.0, 2.26, 2.28],
                   "score": 0.27, "match_error": 1.2 }],
  "tracked": [{ "id": 7, "pattern_name": "TestFigur-4P",
                "center": { "x": 61.2, "y": 44.8 }, "rotation_deg": -143.7,
                "frames_since_match": 0 }]
}
```

`candidates[]` records **matched and rejected** hypotheses incl. the
per-index `deviations`/`tolerances` diagnostics — the evidence
[Metrics & Analysis](metrics.md) folds.

## `<base>.evtest` — raw stream

Every input event in `evtest` text format plus a calibration header —
full reproducibility: `--replay --file <base>.evtest` regenerates the
same frame sequence deterministically. `--convert-device` re-emits it
in another `DeviceProfile`'s raw space.

## Steering a session

- **stdin** (`--record`): type a label + Enter to tag subsequent frames
  (lands in `label`), empty line / `q` stops cleanly.
- **`--record-label <s>`**: the initial label.
- **Interface commands**: `start_recording`/`stop_recording` and
  `set_record_label` steer a live session remotely.

## The analysis loop

```text
record a session  -->  --analyze <base>.jsonl  -->  tune profiles/tolerances
        ^                                                    |
        |----  --replay <base>.evtest (verify)  <------------+
```

Record → analyze → adjust → replay to verify — the training workflow in
[Training](tangibles/training.md).

## `--record` as modifier

Next to `--live`, `--replay` or `--filter`, `--record <base>` is a
recording modifier rather than a mode — the same engine loop runs and
both artifacts capture it: re-record a replay for ablation, record both
sides of a filter session.
