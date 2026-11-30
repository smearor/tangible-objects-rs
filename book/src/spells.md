# Spells

A **spell** is a drawn gesture: the user strokes a shape with one or
more fingers and the daemon recognizes it — a framework primitive like
field sets. The daemon detects; your application decides what it means:
app launcher, menus, a Hyprland workspace switch, game commands.

![Spell stroke](img/strokes.svg)

## The model

```toml
# spells.d/pentagram.toml
name = "Pentagram"
fingers = 2                # simultaneous contacts
corridor = 12.0            # mm — max deviation per stroke
scale_invariant = true     # gesture may be drawn larger/smaller
enabled = true
arming = "exclusive-zone"  # the trigger model

# one [[strokes]] entry per finger — the template polyline (mm,
# normalized: origin at first point)
[[strokes]]
points = [0.0, 0.0, 40.0, 30.0, 20.0, 60.0]
[[strokes]]
points = [0.0, 0.0, -40.0, 30.0, -20.0, 60.0]
```

| Field | Type | Meaning |
|-------|------|---------|
| `name` | `SpellName` | Gesture identity |
| `fingers` | `FingerCount` | Simultaneous contacts the episode requires |
| `corridor` | `Millimeters` | Max deviation per stroke — the Fréchet band around each template |
| `scale_invariant` | `bool` | Normalize scale before scoring |
| `enabled` | `bool` | Disabled spells keep their definition but never dispatch |
| `arming` | `SpellArming` | The trigger that must hold for the episode to arm ([Arming](spells/arming.md)) |
| `strokes` | `Vec<StrokePolyline>` | One template polyline per finger |

## Episode lifecycle

An **episode** spans from the first contact down to all fingers lifted:

```mermaid
stateDiagram-v2
    [*] --> Stroking : contacts down
    Stroking --> Armed : arming condition holds live
    Stroking --> Evaluating : all fingers lifted
    Armed --> Evaluating : all fingers lifted
    Evaluating --> Matched : best score ≤ corridor → SPELL_MATCHED
    Evaluating --> Missed : no template fits
    Matched --> [*]
    Missed --> [*]
```

1. `GestureTracker` accumulates per-slot trajectories.
2. Live **arming** is evaluated during the episode — armed episodes pull
   their slots out of the generic matching pool (no phantom tangibles
   from spell contacts) and into proxy suppression.
3. At liftoff each trajectory is **arc-length resampled** to 64 points,
   translated to origin, optionally scale-normalized.
4. The **discrete Fréchet distance** scores each stroke against its
   template; `k!` permutations assign strokes to fingers; the best
   score across templates wins — `≤ corridor` matches.
5. `LifecycleEvent::SpellMatched` dispatches on every interface — the
   action hook your app subscribes.

## What's inside

- **[Arming](spells/arming.md)**: the four trigger models —
  `exclusive-zone`, `start-spot`, `five-finger-tap`, `tangible-chord` —
  and `free` fallback.
- **[Hands](spells/hands.md)**: `HandProfile`, the five-finger
  constellation that binds a spell to a user.
- **[Training](spells/training.md)**: `TrainSpell` — three repetitions,
  auto-derived corridor, persistent registration.

## Coexistence rules

- **Field exclusion**: a stroke starting inside an enabled field never
  becomes a gesture candidate — occupancy zones are not spell zones.
- **≥2 fingers** sidesteps tangible collision by convention — figures
  don't draw strokes.
- **`exclusive-zone` regions** reject registration when they overlap an
  enabled field — zone↔field exclusivity is validated up front.
- **Spell diagnostics** (`spells_visible` in the GUI) record the best
  match evaluation per episode: per-stroke Fréchet scores vs. corridor,
  finger assignment, near-misses — the tuning view while calibrating
  `corridor`.
