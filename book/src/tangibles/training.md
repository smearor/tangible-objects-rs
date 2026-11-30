# Training

Training captures a real figure's pin geometry into a profile —
measuring beats guessing, because printed pins deviate from the CAD
ideal and panels deviate from each other.

## `--train`

```bash
tangible-objects --train --name pawn --tolerance 5.0
```

Place the figure, let the daemon accumulate stable contact frames, lift
it when the capture settles — the session writes `profiles/pawn.toml`
with the measured `sorted_sides`, `points` and the requested tolerance.
`--tolerance` (default 30 mm) is the training *gate*: contacts farther
than that from the expected pin cloud are ignored while capturing; it
is not the matching tolerance written to the file.

## `trainProfile` over the interfaces

The same capture runs as a control command — GraphQL
`trainProfile(name)`, MCP `train_profile`, D-Bus `train_profile`, CLI
`profiles train`. The GUI's Training mode wraps it interactively
([GUI](../gui.md)).

## After training: tune the tolerances

A trained profile works out of the box; a *tuned* one resists collisions
better:

```bash
# Record a labeled session:
tangible-objects --record rec/run --record-label pawn --profiles profiles

# Offline report suggests per-distance tolerances:
tangible-objects --analyze rec/run.jsonl --profiles profiles
```

The analysis prints a `tolerances = [...]` vector parallel to
`sorted_sides` — the tightest per-index bounds that still accept the
recorded placements. Paste it into the profile TOML; scalar `tolerance`
remains the fallback for indices without an entry
([Metrics & Analysis](../metrics.md)).

## What to check

| Signal | Healthy | If not |
|--------|---------|--------|
| `metrics.patterns[name].tangible_count` | `1` per physical figure | >1 → track expires and respawns; widen tolerance or check pins |
| `partial_match_frames` vs `exact` | mostly exact | partial-heavy → pins lose contact; check conductivity |
| `slot_churn[slot]` | `1` | >1 → pin flapping; dead-zone the spot or fix the foot |
| `--similarity` report | no pair within combined tolerance | shrink tolerances or change geometry |
