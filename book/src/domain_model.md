# Domain Model

Everything an application touches lives in `tangible-objects-model` — a
serde-capable vocabulary shared by the daemon, every interface and every
client. The module layout mirrors the domain: one concept per directory.

```mermaid
graph TD
    classDef raw fill: #1e1e1e, stroke: #00a1e4, stroke-width: 2px, color: #ffffff
    classDef contact fill: #00a1e4, stroke: #ffffff, stroke-width: 2px, color: #ffffff
    classDef entity fill: #89fc00, stroke: #333333, stroke-width: 2px, color: #000000
    classDef cfg fill: #f5b700, stroke: #333333, stroke-width: 2px, color: #000000

    RE["RawEvent<br/><small>evdev triple, SYN_REPORT-delimited</small>"]:::raw
    TP["TouchPoint<br/><small>slot · tracking_id · pos mm</small>"]:::contact
    TT["TrackedTangible<br/><small>id · pose · rotation · pending</small>"]:::entity
    FS["FieldSet / Field<br/><small>named occupancy cells</small>"]:::entity
    DZ["DeadZone<br/><small>suppressed ghost spot</small>"]:::entity
    SP["Spell<br/><small>per-finger stroke templates</small>"]:::entity
    SE["SeatSession / TableTopSeat<br/><small>owned roster of places</small>"]:::entity
    CF["DetectionConfig · Registration<br/><small>owner · lifetime · payload</small>"]:::cfg

    RE --> TP --> TT
    RE --> FS
    RE --> DZ
    RE --> SP
    TT --> SE
    CF --> TT & FS & DZ & SP & SE
```

## The unit spine

Every measure is a `smearor-commons` newtype — positions are
`Vec2<Millimeters>` all the way from the calibrated evdev axes to the
wire; you cannot confuse millimeters with pixels or raw axis values.
Counters are typed too: `FrameCount`, `ContactCount`, `TangibleCount`,
`CandidateCount`.

| Type | Wraps | Used for |
|------|-------|----------|
| `Millimeters` | `f64` | Positions, radii, tolerances, offsets |
| `TouchPointSlot` | `u16` | Kernel `ABS_MT_SLOT` — the *tracking* identity |
| `TrackingId` | `i32` | Kernel `ABS_MT_TRACKING_ID` — contact lifetime, `-1` = lift |
| `TangibleId` | `u64` | A tracked figure instance (session-scoped, monotonic) |
| `PatternId` | `u32` | A registered profile (monotonic, never reused) |
| `PatternName` | `String` | Figure name from the profile |
| `Owner` | `String` | Registration claim — free-form (D-Bus: caller's bus name) |
| `Lifetime` | enum | `Session` (dies with the daemon/owner) or `Persistent` (store) |

## Contacts, frames, poses

- **`TouchPoint`** — one live kernel contact: `slot`, `tracking_id`,
  `pos` in mm. The frame's `touches` is the filtered list;
  `unfiltered_touches` (GUI/snapshot) keeps the pre-filter view for
  diagnostics.
- **`TrackedTangible`** — a matched figure's smoothed pose: `id`,
  `pattern` (`PatternId` + `PatternName`), `center`, `rotation`,
  `frames_since_match`, `pending` (partial-spawn confirmation), plus
  `slot` set for slot-level correlation.
- **`EngineSnapshot`** — the watch-published read model the queries
  serve: `tracked`, `touches`, `active_sets`, `field_sets`,
  `dead_zones`, `metrics`, `device`, recording + GUI display state.
- **`DomainEvent`** — the broadcast event union: `EngineEvent`s (frame
  facts), `SetAction`s (TOS-*), `LifecycleEvent`s (applied control
  commands). See [Events & Subscriptions](events.md).

## Two identities, deliberately distinct

The kernel gives each contact a `TRACKING_ID` per press; the engine
gives each *recognized figure* a `TangibleId` that survives frame gaps.
`slot` bridges them: slots are bound to tangibles by the tracker
([Tracking](tangibles/tracking.md)), so a re-identified figure keeps its
`tangible` while its `tracking_id`s churn underneath. Interfaces report
`TangibleId`/`PatternId` — `tracking_id` is diagnostic detail.

## Registrations carry provenance

Profiles, field sets, dead zones, spells, handprints and seat sessions
all register through the same `Registration` payload: `owner` +
`lifetime` + the typed object. Owners scope mutations and drive cleanup
(D-Bus disconnect, `unregister_owner`); `persistent` lifetimes land in
the runtime store and reload at startup
([Runtime Store](daemon/store.md)).
