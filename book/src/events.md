# Events & Subscriptions

`DomainEvent` is the single typed stream every interface subscription
consumes — GraphQL subscriptions, D-Bus signals and MCP notifications
all map onto it. Three event sources fold into one broadcast channel
(`EngineHandle::events`), so a subscriber needs one stream, not three.

```mermaid
flowchart LR
    subgraph EngineFrame["per SYN_REPORT frame"]
        EE["EngineEvent<br/>touches · tangibles · fields"]
        SA["SetAction<br/>TOS-* (set tracker)"]
    end
    CC["ControlCommand applied<br/>(device loop)"] --> LE["LifecycleEvent"]

    EE & SA --> DE["DomainEvent<br/>broadcast channel"]
    LE --> DE
    DE --> GQL["GraphQL<br/>eventStream subscriptions"]
    DE --> DBUS["D-Bus signals"]
    DE --> MCP["MCP tangible:// resources"]
```

Emission order per frame: engine events first, then the set actions
derived from the new tracked state; lifecycle events arrive whenever a
control command applies. A *rejected* command produces no event —
applied outcomes only.

## `EventKind` — the wire vocabulary

Every event serializes a `kind` discriminant in `SCREAMING_SNAKE`.
`StreamEvent` is `EventKind` minus `LAGGED` — the lag-control event is
never requestable, it fires regardless of your filter.

| Source | `EventKind` | Payload |
|--------|-------------|---------|
| `EngineEvent` | `TOUCH_POINTS_UPDATED` | — (touches ride in the snapshot) |
| | `TANGIBLE_ADDED` / `TANGIBLE_MOVED` / `TANGIBLE_REMOVED` | `tangible` (`TrackedTangible`) |
| | `FIELD_PLACED` / `FIELD_LIFTED` / `FIELD_COUNT_CHANGED` | `fieldSet`, `field`, `count` |
| `SetAction` | `SET_ADDED` / `SET_REMOVED` | `setId` |
| | `OBJECT_ADDED` / `OBJECT_REMOVED` / `OBJECT_MOVED` | `setId` + `tangible` |
| `LifecycleEvent` | `PROFILE_REGISTERED` / `PROFILE_UNREGISTERED` | `patternId`, `name`, `owner` |
| | `FIELD_SET_REGISTERED` / `FIELD_SET_UNREGISTERED` | `name`, `owner` |
| | `DEAD_ZONE_REGISTERED` / `DEAD_ZONE_UNREGISTERED` | `name`, `owner` |
| | `SPELL_REGISTERED` / `SPELL_UNREGISTERED` / `SPELL_MATCHED` | `name` (+ the matched spell) |
| | `HAND_PROFILE_REGISTERED` / `HAND_PROFILE_UNREGISTERED` | `name` |
| | `SEAT_*` (added/updated/removed/bound/absent/claimed/released) | seat payload |
| | `STAGE_REGISTERED` / `STAGE_UNREGISTERED` | stage scope name |
| | `COMPLETION_CHANGED` / `FILTER_MODE_CHANGED` | `detail` (applied value) |
| | `RECORDING_STARTED` / `RECORDING_STOPPED` | `STOPPED` adds `frames` written |
| | `CONFIG_RELOADED` | file-triggered reload |
| runtime | `LAGGED` | `skipped` — events dropped on a lagging subscription |

## `TangibleEvent` — the flattened wire shape

Interfaces serialize one flat struct; `kind` says which fields are
populated (all others stay empty):

| Field | Carries |
|-------|---------|
| `tangible` | `TrackedTangible` for `TANGIBLE_*` + `OBJECT_*` |
| `set_id` | `TangibleSetId` for `SET_*` + `OBJECT_*` |
| `field_set` / `field` | names for `FIELD_*` |
| `count` | `FrameCount` for `FIELD_COUNT_CHANGED` |
| `frames` | `FrameCount` for `RECORDING_STOPPED` |
| `pattern_id` | `PatternId` for `PROFILE_*` |
| `name` | heterogeneous profile/field-set/stage/seat name |
| `owner` | `Owner` on registration events |
| `detail` | applied value on config events |
| `skipped` | drop count on `LAGGED` |

## Subscribing

| Interface | Surface |
|-----------|---------|
| GraphQL | `eventStream(kinds, patternId?, setId?, maxHz?)` — explicit filter; `tangibleEvents(patternId?)`, `fieldEvents(set?)` presets |
| D-Bus | per-kind signals (`tangible_added`, `field_placed`, …) + `lifecycle_event` (JSON string) |
| MCP | no stream — `tangible://` resources are read snapshots |

- `maxHz` throttles the high-rate `TOUCH_POINTS_UPDATED` kind
  (default 30 Hz); all other kinds pass unthrottled.
- `patternId`/`setId`/`fieldSet` narrow the stream **server-side** —
  you don't pay for events you'll discard.

## `LAGGED` recovery

A `LAGGED` event reports how many events your subscription dropped —
the broadcast channel bounded while you fell behind. Recovery is always
the same: re-read the snapshot (`tangibles`, `sets`, `fieldSets`
queries) and continue the stream. The event stream is a *delta channel*,
not a durable log — design consumers to resync on it.
