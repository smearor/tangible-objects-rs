# Profiles & Patterns

A **profile** is the persistent description of a figure; a **pattern**
is its runtime matching form. Profiles live as hand-managed TOML under
`profiles/` or arrive via runtime registration — the TOML shape is
identical either way.

## ProfileFile

```toml
name = "pawn"
enabled = true
num_points = 3
tolerance = 5.0
sorted_sides = [34.1, 36.8, 50.2]
points = [0.0, 0.0, 50.0, 0.0, 0.0, 50.0]
spawn_on_partial = false
spawn_stability = 15
stage = "game"

[[regions]]
x_min = 0.0
y_min = 0.0
x_max = 400.0
y_max = 400.0
```

| Field | Type | Meaning |
|-------|------|---------|
| `name` | `PatternName` | Figure name — carried by every tracked instance and event |
| `enabled` | `bool` | `false` keeps the file but skips registration (default `true`) |
| `num_points` | `PinCount` | Required pin count — the contact arity of a match |
| `tolerance` | `PatternTolerance` | Scalar max deviation per distance (mm) — fallback for every index |
| `tolerances` | `PatternTolerances` | Optional per-distance tolerances parallel to `sorted_sides`; length mismatch → scalar fallback |
| `sorted_sides` | `Distances` | The fingerprint: all `n·(n−1)/2` pairwise pin distances, ascending |
| `points` | flat `Vec<Vec2>` | Optional reference pin positions — required for partial matching |
| `spawn_on_partial` | `bool` | Whether an `n−k` partial match may *spawn* the tangible (default `false`) |
| `spawn_stability` | `FrameCount` | Confirmation window for partial spawns (default 15 frames ≈ 0.25 s) |
| `regions` | `Vec<Region>` | Optional detection regions — the figure may only match inside them; empty = anywhere |
| `stage` | `Option<StageName>` | Pipeline scope this pattern suppresses through; absent = the general stage |

## Loading order

```mermaid
flowchart LR
    subgraph Disk
        TOML["profiles/*.toml"]
        STORE["profiles.d/<br/>persistent registrations"]
    end
    TOML & STORE -->|"load_dir, filename order"| PD["ProfileDir<br/>profiles + errors"]
    PD -->|"sequential PatternId 1..n"| PAT["PatternBuf → PatternSet"]
    PAT --> MATCH["generic matcher"]
    REG["registerPattern"] --> PAT
```

- `PatternId`s are assigned in **filename order** — keep stable names.
- A load failure never aborts the daemon; errors collect in
  `ProfileDir.errors` and print as warnings.
- `from_points`/`to_pattern` round-trip losslessly: training writes
  exactly the shape the loader reads.

## Choosing a fingerprint

Distinctness beats symmetry. Two figures whose sorted distance vectors
agree within tolerance **collide** — the second registration is
rejected (`FINGERPRINT_COLLISION`) and live matching becomes
ambiguous. Practical rules:

- vary **proportions**, not just scale — scaling a triangle scales all
  distances uniformly and shrinks the safe gap to neighbors;
- keep `tolerance` tight enough that no foreign finger constellation
  fits (run `--similarity` to see the pairwise collision surface);
- prefer 3–5 pins: fewer contacts are more reliable on real panels,
  more pins give stronger uniqueness at higher false-partial cost.

## The runtime pattern

`TangiblePattern` adds matching-relevant fields to the file shape:
`ref_points` (for partial matching and pin correspondence) and the
resolved `tolerances` vector. Everything else — spawn flags, regions,
stage — passes through unchanged.
