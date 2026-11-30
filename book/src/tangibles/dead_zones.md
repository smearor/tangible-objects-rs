# Dead Zones

A **dead zone** blacklists a circular spot on the surface: contacts
inside its radius are dropped at ingest — ghost contacts from stuck MT
slots or damaged sensor elements never reach tracking, matching, fields
or metrics. Zones complement `--edge-filter-mm` (the panel border
margin): edge ghosts follow the bounds, dead zones catch arbitrary
positions inside them.

![Dead zone](img/dead-zone.svg)

## Model

```toml
# dead_zones.d/spot-1.toml (persistent store)
name = "spot-1"
center = [412.0, 380.5]   # mm
radius = 20.0             # mm — default when omitted
enabled = false           # observe without suppressing
```

| Field | Type | Meaning |
|-------|------|---------|
| `name` | `DeadZoneName` | Zone identity — **the name is the key** (rename via `RenameDeadZone`) |
| `center` | `Vec2<Millimeters>` | Spot position in calibrated mm |
| `radius` | `Millimeters` | Suppression radius (5–500 mm in the GUI) |
| `enabled` | `bool` | `false` observes the spot without dropping contacts — the probe for "is the ghost still there?" |

## Registering

`registerDeadZone { name, center, radius }` on GraphQL/D-Bus/MCP (or the
dead-zones card's Add button, which zones the single live contact).
`SetDeadZoneRadius`, `SetDeadZoneEnabled`, `RenameDeadZone` and
`UnregisterDeadZone` mutate the live set; `persistent` lifetime writes
`dead_zones.d/*.toml` and reloads at startup.

## The `enabled` probe

`DeadZones::contains` honors `enabled` — a disabled zone does **not**
suppress. But the engine still attributes contacts to it every frame:
the "is the ghost still there" gauge lives *independent of* the flag.

```text
disabled + hits = 0   → the spot went quiet — safe to remove
disabled + hits > 0   → the ghost still fires — re-enable, don't delete
```

That is how you *release* a zone deliberately instead of guessing:
disable, watch `metrics.dead_zones[name]` decay to silence, then
unregister.

## Per-zone runtime metrics

Every zone accumulates counters into `SessionMetrics.dead_zones` —
hit rate, silence age, suppression share, flapping and offset spread:

| Counter | Answers |
|---------|---------|
| `hit_frames`, `first/last_hit_frame` | Since when, and how long quiet (`frames − last`) |
| `contacts`, `suppressed` | How many contact-frames inside; how many were actually eaten (enabled) |
| `hits_while_tracked` | Danger gauge — hits during active tracking mean the zone eats real contacts |
| `transitions` | Hit↔miss edges — flapping vs. steady ghost |
| `max_offset`, `mean_offset` | How central the ghost sits — `max + margin` is the radius you may tighten to |
| `id_churn` | Distinct tracking IDs — `1` = continuous contact, high = kernel re-registering |

`SessionMetrics.dead_zone_cohits` counts pairwise co-occurrence — two
zones that fire often but never together score as *alternating ghosts*:
likely one wandering spot, better covered by a single wider zone.

## GUI

The dead-zones card lists live hits (red dot), a hit-rate meter, Ø/max
offset, editable radius and the enable switch; the ring visualization
floods red while a contact sits inside. `PersistDeadZones` writes the
live set to `dead_zones.d`.
