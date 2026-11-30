# Registration

Applications register figure profiles, field sets, dead zones, spells
and handprints **at runtime** instead of shipping files. Registrations
carry an **owner** and a **lifetime**; the daemon validates and answers
with *typed results*, not fire-and-forget.

## Payloads

| Kind | Payload | Becomes |
|------|---------|---------|
| `Pattern` | `ProfileFile` (usually `from_points`) | `TangiblePattern` with a fresh monotonic `PatternId` |
| `FieldSet` | `FieldSet` (the `--fields` TOML shape) | Occupancy grid, rejected on overlapping fields |
| `DeadZone` | `DeadZone { name, center, radius }` | Ingest suppression circle (radius default 20 mm) |
| `Spell` | `Spell` TOML | Gesture template + arming |
| `HandProfile` | `HandProfile` TOML | Five-finger constellation for per-user arming |
| `Seat`/`SeatSession` | seat session ops | Owned roster of tabletop places |

```jsonc
// GraphQL registerPattern(input: {...}):
{ "name": "pawn",
  "points": [0,0, 50,0, 0,50],   // flat mm pin coords
  "toleranceMm": 5.0,
  "spawnOnPartial": false,       // optional
  "spawnStability": 15,          // optional
  "stage": "game" }              // optional pipeline scope
```

## Result types

Register mutations return **unions** so a rejection carries
machine-readable detail:

| Union | Members |
|-------|---------|
| `RegisterPatternResult` | `Registered → PatternRegistered { patternId }` · `Rejected → RegistrationRejected` |
| `RegisterFieldSetResult` | `Registered → FieldSetRegistered { name }` · `Rejected` |
| `RegisterDeadZoneResult` | `Registered → DeadZoneRegistered { name }` · `Rejected` |

`RegistrationRejected { reason, kind, overlap }` — switch on `kind`:

| `RejectionKind` | Meaning |
|-----------------|---------|
| `PATTERN_NOT_FOUND` | Referenced ID is not registered |
| `FINGERPRINT_COLLISION` | Distance fingerprint collides with a live pattern within tolerance |
| `FIELDS_OVERLAP` | Two fields intersect — `overlap` carries the pair + region |
| `DUPLICATE_FIELD_SET` / `DUPLICATE_DEAD_ZONE` | Name already registered |
| `PROFILE_ALREADY_OWNED` | Profile claimed by a different application |
| `PROFILE_NOT_OWNED_BY` | Releasing a profile you don't own |

D-Bus surfaces the same rejections as `fdo::Error` carrying the
`RegistrationError` message.

## Rules

- **Fingerprint collision → reject**: nothing changes; check the live
  set via `profiles` first or verify against `--similarity` output.
- **Monotonic `PatternId`s**: a freed ID is never reused — a stale
  `pattern_id` can never silently point at a different figure.
- **`updateProfile` keeps the ID**: replaces geometry/name/stage in
  place; applies to *new* matches while tracked tangibles keep their
  recorded pose.
- **`owner`** is free-form; on D-Bus an empty owner defaults to the
  caller's unique bus name — the daemon watches `NameOwnerChanged` and
  drops the caller's session registrations on exit.
- **`lifetime`**: `session` (default, dies with owner/daemon) or
  `persistent` (written to the runtime store, reloaded at startup —
  [Runtime Store](../daemon/store.md)).

## Adopting existing profiles

An app can **claim** a profile it did not create — `ClaimProfile` binds
a static or foreign-owned profile to an owner so updates and
unregistration succeed under that identity; `ReleaseProfile` hands it
back. The claim keeps the `PatternId`, so event consumers see no
discontinuity.

## Cleanup

| Trigger | Effect |
|---------|--------|
| `unregisterPattern` / `unregisterFieldSet` / … | removes that object; lifecycle event fires |
| `unregisterOwner` | drops **every** registration of an owner — the app-shutdown call |
| D-Bus disconnect | same as `unregisterOwner` for the vanished bus name |
| `unregister*` on a persistent registration | also deletes the store file (`unpersist`) |

`ProfileRegistered`/`ProfileUnregistered` lifecycle events tell
*other* subscribers the live set changed.
