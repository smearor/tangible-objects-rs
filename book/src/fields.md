# Field Sets

A **field set** declares a named grid of occupancy cells for anonymous
single-contact markers — the cheapest tangible there is. Detection is
*occupancy*: `placed` when a cell gains a contact, `lifted` when it
becomes empty, debounced over `stability` consecutive frames in both
directions.

![Field grid](img/fields.svg)

## File format

```toml
name = "chess"
stability = 2            # optional, frames to confirm both directions
suppress = false         # optional: contacts inside never reach the OS

[window]                 # optional: fields become window-relative
x_offset = 50.0          # window's top-left corner, screen mm
y_offset = 30.0
width = 400.0            # optional: fields are normalized 0.0..=1.0
height = 400.0

[[fields]]
name = "a1"
x_min = 0.0
y_min = 0.0
x_max = 100.0            # mm — or 0.0..=1.0 when width/height are set
y_max = 100.0
```

- Fields in a set must be **disjoint** — overlapping sets are rejected
  at load/registration (`FIELDS_OVERLAP` carries the offending pair).
- Without `[window]`: screen-absolute millimeters. With `[window]`:
  relative to `x_offset`/`y_offset`; with `width`/`height` additionally
  normalized `0.0..=1.0` — the chess board follows the app window.
- `suppress = true` merges field contacts into the proxy's suppression
  set in `--filter` mode — a chess marker no longer taps the UI.
  Suppression is immediate (not debounced).

## Runtime registration

Field sets register like profiles: `registerFieldSet` (GraphQL),
`register_field_set` (MCP TOML string, D-Bus) with `owner` and
`lifetime` — `persistent` writes `fields.d/` and reloads at startup.
`unregister_field_set`/`unregister_owner` remove them; active sets are
listed via `fieldSets` and the snapshot `field_sets`
([Registration](tangibles/registration.md)).

## Events

| `EventKind` | Payload | Meaning |
|-------------|---------|---------|
| `FIELD_PLACED` | `fieldSet`, `field`, `count` | cell count went 0 → n after `stability` frames |
| `FIELD_LIFTED` | `fieldSet`, `field`, `count` | cell count went n → 0 after `stability` frames |
| `FIELD_COUNT_CHANGED` | `fieldSet`, `field`, `count` | debounced count changed (multi-contact cells) |

Subscribe via `eventStream`/`fieldEvents(set?)` (GraphQL), the
`field_placed`/`field_lifted`/`field_count_changed` signals (D-Bus), or
read `tangible://field-sets` (MCP snapshot).

## Startup

```bash
--live   --fields fields/chess.toml      # one set
--filter --fields fields/                # all *.toml in a directory
```

Fields also *exclude* spell strokes: a contact starting inside an
enabled field is never a gesture candidate — the chess board won't
accidentally cast spells ([Spells](spells.md)).
