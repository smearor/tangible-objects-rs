# Tangible Object Sets

A **set** groups tangibles that activate and report together — the
composite object your application actually cares about. Two wooden
blocks on an e-book reader, a player's three tokens, a gamepad made of
figures: declared once, activated by presence.

## Activation hysteresis

```mermaid
stateDiagram-v2
    [*] --> Inactive
    Inactive --> Active : all mandatory members tracked
    Active --> Inactive : no mandatory member remains
    Active --> Active : ≥1 mandatory member remains<br/>(move/remove/add others freely)
```

The hysteresis is the point: with two mandatory blocks forming an "open
book", either block can be lifted, moved and swapped while the set stays
active — only losing *all* mandatory members closes it. `additional`
members never affect activation; they just report while the set lives.

## `TangibleSet`

```toml
# sets.d/book.toml (or runtime-registered)
name = "book"
mandatory = ["cover-left", "cover-right"]   # pattern names → PatternIds
additional = ["bookmark"]
```

| Field | Type | Meaning |
|-------|------|---------|
| `id` | `TangibleSetId` | Set identity |
| `name` | `String` | Human-readable name |
| `mandatory` | `Vec<PatternId>` | All present → activate; none left → deactivate |
| `additional` | `Vec<PatternId>` | Optional members — reported, never gating |

`TangibleSetState` joins the definition with the live `active` flag —
the `sets` query and the snapshot `active_sets` expose it.

## Events

`SetTracker` diffs every frame's tracked set against the members and
yields `SetAction`s folded into the `DomainEvent` stream:

| `SetAction` | `EventKind` | When |
|-------------|-------------|------|
| `SetAdded` | `SET_ADDED` | all mandatory members became present |
| `SetRemoved` | `SET_REMOVED` | the last mandatory member disappeared |
| `ObjectAdded` | `OBJECT_ADDED` | a member appeared in an active set |
| `ObjectRemoved` | `OBJECT_REMOVED` | a member disappeared from an active set |
| `ObjectMoved` | `OBJECT_MOVED` | a member's pose changed in an active set |

`OBJECT_*` fire only while the set is active — subscribe with
`setId` to scope the stream to one set
([Events & Subscriptions](events.md)).
