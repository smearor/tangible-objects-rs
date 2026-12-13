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
    FS --> PS["PassthroughStage<br/>policy=passthrough sets"]
    PS --> TN["TangibleStage<br/>«name» (scoped patterns)"]
    TN --> OUT["virtual uinput clone"]
```

| Stage | Created by | Suppresses | Policy |
|-------|-----------|------------|--------|
| `TangibleStage` «general» | `Pipeline::new()` — always first | slots of exact matches (+ `exact` completions) of unscoped patterns | `FilterMode`, own stability gate/hysteresis |
| `TangibleStage` «name» | first `stage = "name"` pattern or `registerStage` | same, for patterns of that scope | own `FilterMode` per scope |
| `EdgeStage` | `--edge-filter-mm` + calibrated surface | contacts within `margin` of the panel border | none — positional |
| `ZoneStage` | `--zone x0,y0,x1,y1` (repeatable) | contacts inside masked rectangles | none — positional |
| `FieldStage` | lazily on the first `set_field_sets` call | contacts inside `suppress = true` fields | none — field-driven |
| `PassthroughStage` | lazily when the first `policy = "passthrough"` set arrives | *nothing* — it only marks slots inside passthrough fields | mark-only — see below |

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

## Passthrough marking

`PassthroughStage` is the odd one out: it never drops an event. It
*marks* slots whose position sits inside an enabled
`policy = "passthrough"` field (`Shape::contains` — circles and
polygons hit-test as their real geometry, not their bounding box).
`EmitBoundary` consults the mark in two places:

- A contact starting in a passthrough region is **never `held`** —
  its events reach the clone from the very first frame, bypassing
  the guarded withholding entirely.
- A `held` contact whose position drifts into a passthrough region
  is **released and replayed** on the next frame — a set registered
  mid-gesture unfreezes the finger.

Overlaps resolve by **stage order, not by policy**: the
`suppresses`-check in `EmitBoundary::finish` runs *before* the
passthrough bypass, so a dead zone, edge band, zone rect or suppress
field always wins over a passthrough declaration — safety over
convenience, a ghost point eats through a passthrough region too
(`DeadZone`/`Edge` > `Suppress` > `Passthrough`).

On the detection side passthrough slots are **reserved**: generic
pattern matching cannot form new matches inside them, while the
`FieldTracker` stays policy-agnostic — occupancy events
(`FIELD_PLACED`/`LIFTED`/`COUNT_CHANGED`) fire for passthrough fields
just like suppress fields.

One observable side effect worth knowing: passthrough contacts
produce frames, and every frame runs `EmitBoundary::finish` — so a
busy passthrough surface *shortens the effective still-time* of
held non-passthrough contacts elsewhere (they get released sooner).
Harmless and arguably beneficial, but it means hold latency on a
mixed surface isn't constant.
