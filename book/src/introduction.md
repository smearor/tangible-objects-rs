# Introduction

Welcome to the documentation for `tangible-objects-rs`.

`tangible-objects` is a Rust workspace that turns a **capacitive multitouch
surface** — the Smearor smart desk — into a detection engine for **physical
objects**: a daemon reads the raw evdev contact stream, recognizes marked
figures (tangibles), occupancy fields, seats and drawn gestures (spells), and
publishes everything over typed interfaces to any number of applications.

## Why tangible-objects?

A touch table alone reports fingers. Applications want *things*: the chess
pawn at `a1`, the player token on the left edge, the pentagram somebody just
drew to open a menu. `tangible-objects` sits between the kernel and your
application and answers exactly that:

1. **Physical objects become tracked entities.** A 3D-printed figure with
   conductive pins is matched by its pin-distance fingerprint, then tracked
   with a stable identity, smoothed pose and rotation — your app sees
   `TangibleAdded`/`Moved`/`Removed`, not coordinate noise.
2. **Fields turn regions into occupancy events.** Named cells on the surface
   report `placed`/`lifted` for anonymous single-contact markers — a chess
   board needs no training at all.
3. **Spells are drawn gestures.** Per-finger polylines matched against
   templates with an explicit arming model — a framework primitive like
   fields, dispatched to whatever the application decides.
4. **Detection is shared, not exclusive.** One daemon feeds GraphQL, D-Bus
   and MCP in parallel — several applications consume the same live state
   and register their own profiles, fields and zones at runtime.
5. **Tangibles don't have to break the desktop.** The filter proxy clones
   the device and suppresses recognized contacts, so a figure on the table
   stops being a ghost mouse — scoped per application stage.

## Where it sits in the stack

```mermaid
graph TD
    classDef app fill: #dc0073, stroke: #ffffff, stroke-width: 2px, color: #ffffff
    classDef lib fill: #89fc00, stroke: #333333, stroke-width: 2px, color: #000000
    classDef daemon fill: #00a1e4, stroke: #ffffff, stroke-width: 2px, color: #ffffff
    classDef hw fill: #1e1e1e, stroke: #00a1e4, stroke-width: 2px, color: #ffffff

    Apps["Your application<br/><small>tangibles-chess · qdo36 · memo · ideas-board</small>"]:::app
    FB["floating-board<br/><small>cards · seats · tabletop layout</small>"]:::lib
    Commons["smearor-commons<br/><small>geometry · color · drawing · layout · timing</small>"]:::lib
    Daemon["tangible-objects daemon<br/><small>detection engine + GraphQL / D-Bus / MCP</small>"]:::daemon
    HW["evdev multitouch surface<br/><small>the Smearor table</small>"]:::hw

    Apps --> FB
    Apps --> Commons
    Apps -->|"queries · mutations · subscriptions"| Daemon
    FB --> Commons
    Daemon --> Commons
    Daemon --> HW
```

- **`smearor-commons`** supplies the technical vocabulary: `Millimeters`/`Pixels`
  vectors, `Fraction`, `Seat`/`TableSide`, drawing and timing primitives. This
  book assumes it — every position and radius you see is a commons newtype.
- **`tangible-objects`** (this repository) supplies the *detection domain*:
  contact → touch frame → matched tangible → tracked pose → domain event.
- **`floating-board`** is the usual UI partner: draggable, rotatable cards on
  the tabletop that seat layout and tangible poses drive. It is optional —
  the daemon speaks wire protocols, not widgets.

## What lives in this workspace

| Crate | Role |
|-------|------|
| `tangible-objects-model` | The domain vocabulary every side shares: `TouchPoint`, `TrackedTangible`, `TangiblePattern`, `FieldSet`, `DeadZone`, `Spell`, `Seat`, `DomainEvent` |
| `tangible-objects-engine` | The detector: `RawEvent` stream in, `EngineFrame` + `EngineEvent`s out |
| `tangible-objects-runtime` | The event hub: broadcast `DomainEvent`s, watch `EngineSnapshot`, mpsc `ControlCommand`s |
| `tangible-objects` (daemon) | The binary that owns the device loop and spawns the interfaces |
| `tangible-objects-graphql` / `-dbus` / `-mcp` | The three wire surfaces, all backed by the same runtime handle |
| `tangible-objects-client` / `-cli` / `-tui` | The typed client library and two front-ends on top of it |
| `tangible-objects-gtk` | The daemon-embedded fullscreen visualization (`--gui`) |
| `tangible-objects-analysis` | Offline recording reports and similarity analysis |

## Reading this book

Building an application? Read [Usage](usage.md) first — it walks a consumer
through daemon, client and event stream in one sitting. Then pick the
chapter for the primitive you need: [Tangibles](tangibles.md) for marked
objects, [Field Sets](fields.md) for occupancy grids, [Spells](spells.md)
for gestures, [Seats](seats.md) for per-user anchoring. [Events &
Subscriptions](events.md) and [Interfaces](interfaces.md) describe the wire;
[Filter Proxy](proxy.md) covers keeping tangibles out of the OS.
