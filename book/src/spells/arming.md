# Arming

Arming decides *whether an episode may dispatch at all* — a deliberately
explicit gate instead of match probability, so a stroke in the wrong
place or from the wrong context can't accidentally trigger. Evaluation
runs **live** during the episode (driving suppression) and again at
liftoff (driving dispatch).

## The four models

```toml
# exclusive-zone: every stroke point must stay inside the region
arming = { type = "exclusive-zone", region = { x_min = 0.0, y_min = 0.0, x_max = 300.0, y_max = 300.0 } }

# start-spot: only the first contact of the episode must land inside
arming = { type = "start-spot", region = { x_min = 0.0, y_min = 0.0, x_max = 300.0, y_max = 300.0 } }

# five-finger-tap: a five-contact tap primes the spell — optionally
# bound to a registered handprint
arming = { type = "five-finger-tap", hand = "andreas" }   # hand optional

# tangible-chord: a tracked tangible's presence arms; optional pattern
arming = { type = "tangible-chord", pattern = "eifelturm-gross" }

# free: no gate — every matching stroke dispatches
arming = "free"
```

| Model | Arms when | Use for |
|-------|-----------|---------|
| `exclusive-zone` | **all** stroke points stay inside `region` | menu gestures that only exist in one corner |
| `start-spot` | the **first** contact lands in `region` | direction-free drawing starting on a trigger pad |
| `five-finger-tap` | 5 contacts within 150 ms spread, held 400 ms → 10 s latch | per-user arming (with `hand`), deliberate "listen now" |
| `tangible-chord` | a tracked tangible (optionally of `pattern`) is present | gestures bound to an object — draw *next to* the figure |
| `free` | always | unrestricted strokes — the fallback and the default |

## Effects while armed

- **Suppression**: armed episode slots join `gesture_slots` — the proxy
  holds their events back; at `EmitBoundary` consumed slots are dropped,
  never replayed. A spell stroke isn't a tap.
- **Matching-pool exclusion**: the episode's slots are removed from the
  generic tangible matcher — spell contacts can't compose a phantom
  figure.
- **Zone reservation**: `exclusive-zone` contacts are reserved out of
  the pool for *new* matches (incumbent tracks may still draw through —
  a held figure doesn't break just because you draw beside it).

## Constraints

- `exclusive-zone`/`start-spot` regions **reject registration** when
  they overlap an enabled field — no ambiguous territory between the
  two primitives.
- `five-finger-tap` without `hand` accepts any five-finger
  constellation; with `hand` it requires the registered `HandProfile`'s
  constellation ([Hands](hands.md)).
- `tangible-chord` uses the marker's center path as the anchor; liftoff
  of the tangible ends the armed window.
