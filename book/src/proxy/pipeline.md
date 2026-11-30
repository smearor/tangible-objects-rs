# Pipeline

`--filter` does not run one monolithic filter — it runs a `Pipeline` of
stages (`crates/engine/src/proxy`), each a frame-buffered suppression
unit. The output of stage *i* feeds stage *i+1*; the last stage emits on
the uinput clone.

## Stage chain

```mermaid
flowchart LR
    RAW["raw evdev events<br/>grabbed device"] --> ASM["frame assembly<br/>(buffered until SYN_REPORT)"]
    ASM --> TG["TangibleStage<br/>«general» (always first)"]
    TG --> EG["EdgeStage<br/>--edge-filter-mm"]
    EG --> ZO["ZoneStage<br/>--zone regions"]
    ZO --> FS["FieldStage<br/>suppress=true field sets"]
    FS --> TN["TangibleStage<br/>«name» (scoped patterns)"]
    TN --> OUT["virtual uinput clone"]
```

| Stage | Created by | Suppresses | Policy |
|-------|-----------|------------|--------|
| `TangibleStage` «general» | `Pipeline::new()` — always first | slots of exact matches (+ `exact` completions) of unscoped patterns | `FilterMode`, own stability gate/hysteresis |
| `TangibleStage` «name» | first `stage = "name"` pattern or `registerStage` | same, for patterns of that scope | own `FilterMode` per scope |
| `EdgeStage` | `--edge-filter-mm` + calibrated surface | contacts within `margin` of the panel border | none — positional |
| `ZoneStage` | `--zone x0,y0,x1,y1` (repeatable) | contacts inside masked rectangles | none — positional |
| `FieldStage` | lazily on the first `set_field_sets` call | contacts inside `suppress = true` fields | none — field-driven |

The chain preserves **insertion order**: the general stage is always
first; edge/zone/field stages append at startup when configured; named
tangible stages append whenever their first scoped pattern or
`registerStage` arrives — a late-registered stage sits *behind* the
positional stages. Suppressed slots are invisible to later stages'
matching — ordering is semantic: what an earlier stage drops never
reaches a later stage's classifier.

## Scopes: implicit vs. explicit

A `StageName` scope lives and dies with its patterns **or** with an
explicit registration:

- **Implicit**: `sync_scopes` diffs the pipeline's tangible scopes
  against the engine's pattern scopes each frame; a new `stage = "…"`
  pattern spawns the stage, the last scoped pattern's removal drops it.
- **Explicit**: `registerStage`/`unregisterStage` create and drop the
  scope directly — a stage can outlive its patterns (a pre-registered
  scope waiting for its app).

A stage only suppresses **its own scope's** matches: a `"game"` pattern
can never be eaten by the `"tools"` policy — scope is the isolation
boundary.

## Frame buffering

Each stage buffers one frame (`push` per event, `finish` at
`SYN_REPORT`) so it can drop contacts *retroactively* within the frame —
the per-frame emission on the clone is the filtered stream, not a
filtered tap. `StageMetrics` count per-stage suppressed/forwarded
contacts for diagnostics.
