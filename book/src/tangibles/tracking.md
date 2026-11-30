# Tracking

Matching says *what* a contact constellation is; tracking keeps *who* it
is across frames. Three mechanisms prevent identity churn: slot
affinity, reserved slots and missing-point completion.

## Slot affinity

The `Tracker` binds the matched figure's touch **slots**
(`ABS_MT_SLOT`) to its `TangibleId`. Next frame the incumbent re-matches
on *its own* slots before the generic matcher runs — a slightly better
scoring composition can never steal the identity.

- Slot = stable identity across frames; touch indices are frame-local
  and meaningless.
- `TRACKING_ID = −1` ends the slot's binding immediately (real lift).
- Bound slots live in `slot_set`/`bound_slots` per `TangibleId`.

## Reserved slots

Bound slots are excluded from the generic matching pool — even while
the incumbent *fails* to match. Reservation ends only when the track
expires (`max_frames_without_match`, default 30) or the slot dies.
Consequence: a phantom built from two pins of figure A plus one of
figure B cannot form, because B's slots stay reserved for B.

## Missing-point completion

When a partial match leaves `n−k` pins matched, the engine predicts
each missing pin from the similarity transform of the kept pins and —
per `CompletionConfig` — *claims* a slot near the prediction:

| Knob | Default | Effect |
|------|---------|--------|
| `mode` | `match` | `match` claims only the matched pins' continuation; `exact` requires full exactness to claim |
| `radius` | `2.0 × tolerance` | How far a claimable slot may sit from the prediction |
| `max_missing` | `1` | Max pins a completion may synthesize |
| `persist` | on | `off` leaves claimed slots unbound — claimed pins don't extend the track |

Completion keeps a tracked figure alive through transient pin loss —
the cost is that a *lifted* figure may synthesize a ghost pin for one
frame before expiry.

## Partial spawns and `pending`

A partial match may *create* a track only when the profile opts in
(`spawn_on_partial`); incumbent re-matching never consults the flag.
Partial-spawned tangibles start **`pending`**: slots reserved, but no
`TangibleAdded` until

- the partial held `spawn_stability` consecutive frames (default 15), or
- an exact match on the same slots confirms instantly.

Pending tangibles appear in `tracked` with `pending = true`, render
dimmed in the GUI and suppress nothing.

## Expiry

`frames_since_match` counts consecutive miss frames; at
`max_frames_without_match` the track dies and `TangibleRemoved` fires.
The metric `tangible_count` per pattern exposes re-ID churn — a figure
that keeps expiring and respawning shows `> 1`.

## Pose smoothing

`smoothing-alpha` (default 0.6) blends the raw matched pose into the
reported `TrackedTangible.center`/`rotation` — EMA smoothing trades a
little latency for a stable visual position. `0` disables.
