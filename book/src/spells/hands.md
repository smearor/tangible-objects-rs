# Hands

A **hand profile** is a named five-finger constellation — your palm's
contact geometry fingerprint. It makes `five-finger-tap` arming
**per-user**: a spell bound to `"andreas"` only arms for that hand, so
several users on one table can't trigger each other's gestures.

## `HandProfile`

```toml
# hands.d/andreas.toml
name = "andreas"
tolerance = 15.0                     # mm — per-index deviation bound
points = [0.0, 0.0, 45.0, -20.0, 70.0, 0.0, 55.0, 35.0, 25.0, 60.0]
# sorted_sides is derived: the pairwise-distance fingerprint
```

| Field | Type | Meaning |
|-------|------|---------|
| `name` | `HandName` | The identity a `five-finger-tap` arming binds to |
| `tolerance` | `Millimeters` | Max per-index deviation from the reference constellation |
| `points` | flat `Vec<Vec2>` | Five reference contact positions |
| `sorted_sides` | derived | The pairwise-distance fingerprint — rotation- and translation-invariant like pattern matching |

A live five-contact constellation matches when every per-index
deviation stays within `tolerance` — same fingerprint logic as tangible
matching, applied to a hand.

## Registration

`registerHandProfile`/`unregisterHandProfile` on GraphQL, D-Bus and MCP
(same owner/lifetime rules as every registration —
[Registration](../tangibles/registration.md)); `persistent` writes
`hands.d/` and reloads at startup. `LifecycleEvent::HandRegistered`/
`HandUnregistered` publish the change.

## In arming

```toml
# spells.d/andreas-menu.toml — only Andreas' hand primes this spell
arming = { type = "five-finger-tap", hand = "andreas" }
```

- Without `hand`, the tap accepts any five-finger constellation.
- With `hand`, the tap's contacts must *also* match the profile's
  constellation within its tolerance.
- The match is evaluated against the tap's 5 contacts at the moment
  they cluster — one hand, one identity, one armed window.
