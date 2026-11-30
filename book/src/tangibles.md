# Tangibles

A **tangible** is a physical object the surface can recognize: typically
a 3D-printed figure whose conductive foot pins register as ordinary
touch contacts. The daemon recognizes the figure by the *geometry of its
pins* — not by any electronics in the object — so any conductive marker
in a stable arrangement works.

![Fingerprint](tangibles/img/fingerprint.svg)

The figure above is recognized because its three pins sit at distances
`[34.1, 36.8, 50.2]` mm from each other — a **fingerprint** that is
invariant under translation and rotation. Place it anywhere, turn it any
way: the sorted distance vector stays the same.

## What's inside

- **[Profiles & Patterns](tangibles/profiles.md)**: the on-disk TOML
  profile, the fingerprint model, per-distance tolerances, detection
  regions and pipeline stages.
- **[Matching](tangibles/matching.md)**: how a frame's contacts become a
  `PatternMatch` — candidate enumeration, deviation scoring, partial
  matches.
- **[Tracking](tangibles/tracking.md)**: what keeps an identity stable —
  slot affinity, reserved slots, missing-pin completion, partial spawns
  and the `pending` state.
- **[Registration](tangibles/registration.md)**: runtime profiles with
  owner and lifetime, typed rejection kinds, adopting and updating.
- **[Training](tangibles/training.md)**: capturing a figure's geometry
  into a profile — `--train`, `trainProfile` and tolerance tuning.
- **[Dead Zones](tangibles/dead_zones.md)**: blacklisting defective
  sensor spots — suppress contacts inside a radius, observe them while
  disabled.

## The lifecycle at a glance

```mermaid
stateDiagram-v2
    [*] --> Contact : pin touches surface
    Contact --> Matched : fingerprint fits within tolerance
    Matched --> Tracked : spawn → TANGIBLE_ADDED
    Matched --> Pending : partial spawn (spawn_on_partial)
    Pending --> Tracked : spawn_stability frames or exact match
    Tracked --> Tracked : TANGIBLE_MOVED (pose updates)
    Tracked --> Expired : misses budget exhausted
    Expired --> [*] : TANGIBLE_REMOVED
```

| Your app sees | When |
|---|---|
| `TangibleAdded` | a figure's identity is born (after `pending` for partial spawns) |
| `TangibleMoved` | the smoothed pose updates (most frames while touched) |
| `TangibleRemoved` | the track expires or the figure lifts |
| `tracked` (snapshot) | the full live roster incl. `pending` entries |

Suppression is orthogonal: with `--filter`, recognized contacts never
reach the OS — per [Filter Mode](proxy/suppression.md).
