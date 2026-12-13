# Suppression

`FilterMode` is the policy each `TangibleStage` runs — *when* a matched
contact gets eaten and *what leaks* while the classification settles.
Set it per stage via `set_filter_mode(mode, stability?, stage?)`.

## The five policies

| `FilterMode` | Behavior | Leak | Use for |
|--------------|----------|------|---------|
| `Off` | every event passes through | everything | detection without suppression (`--live`) |
| `Immediate` | suppress slots on the first matched frame | zero for real tangibles; one-frame phantom match eats a contact for the hysteresis window | fully-trained setups where every match is trusted |
| `Gated` | suppress only after `STABILITY_GATE` consecutive matched frames | a tangible leaks ~1 frame on placement | balanced default — phantom matches never suppress |
| `Guarded` | hold every new contact's events until the first evaluation classifies it | nothing — finger contacts appear ~1 frame late but complete | safest — no tap ever escapes misclassification |
| `TangiblesOnly` | suppress every contact — tangible and finger | nothing reaches the OS; engine tracks internally | dedicated tabletop setups where only figure state matters |

`stability` sets the `STABILITY_GATE`/`hysteresis` frames (default 2)
for `Gated`/`Guarded` — how many consecutive matched frames must hold
before suppression locks in, and how long it persists after a miss.

## What "suppress" means per contact

Suppression is **slot-level**: a matched slot's events are withheld
from the clone; the slot's contacts continue tracking internally. Three
special cases:

- **Partial matches are never suppressed** — eating the remaining pins
  of a half-lifted figure would eat the lift gesture.
- **`exact`-mode completions** suppress too (`match`-mode claims stay
  touchable — a predicted pin isn't proof enough to eat).
- **Consumed slots** (spell-armed gestures) are *dropped* at the emit
  boundary, not replayed — a drawn stroke never becomes a tap
  ([Arming](../spells/arming.md)).

## Field-set policies

`FilterMode` is the *stage-level* dial; `FieldPolicy` is the
*set-level* counterpart for field sets — what a declared region means
for the contacts inside it:

- **`suppress` (default)** — the classic behavior: fields with
  `suppress = true` merge their contacts into the suppression set
  immediately (positionally, not debounced); `suppress = false` makes
  the set observe-only — occupancy events without hiding anything.
- **`passthrough`** — the inverse declaration: contacts inside
  passthrough fields bypass suppression *and* the guarded withholding,
  flowing to the clone from frame 1. The stage only *marks* slots —
  `EmitBoundary` skips the `held` state for them
  ([Pipeline](pipeline.md)).

An app reaching for `passthrough` is typically saying *"this surface
region is an app window — don't guard its taps"*. Overlaps always
resolve in favor of suppression: a dead zone, edge band or suppress
field covering the same spot wins over a passthrough declaration —
a ghost point is eaten even inside a passthrough region.

Occupancy events (`FIELD_PLACED`/`LIFTED`/`COUNT_CHANGED`) fire for
passthrough fields exactly like suppress fields — the tracker does
not care about the policy.

## Legacy modes

`--legacy <auto|always|never>` controls the pre-MT `BTN_TOUCH`/`ABS_X/Y`
single-touch events alongside the MT slots:

| Mode | Effect |
|------|--------|
| `auto` (default) | legacy events suppressed whenever the MT slot is suppressed |
| `always` | every legacy event suppressed |
| `never` | legacy events always forwarded |

Some panels emit both protocols for one contact — `auto` keeps the
streams consistent.

## The take-away for apps

- **Default to `Guarded`** for correctness — fingers stay functional,
  nothing escapes misclassification; switch to `Gated` if the one-frame
  finger latency matters.
- **`TangiblesOnly`** is the tabletop-only mode — the surface becomes a
  pure tangible sensor.
- **`Immediate`** trades a rare false-eat for zero-leak — only when
  profiles are proven.
