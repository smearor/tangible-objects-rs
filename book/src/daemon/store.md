# Runtime Store

Persistent registrations don't vanish on restart — they land in
`*.d` directories under the daemon's config root
(`~/.config/tangible-objects/` by default) and reload at startup.
Session-lifetime objects never touch the store.

| Directory | Written by | Content |
|-----------|-----------|---------|
| `profiles/` | you (static registry) | `ProfileFile` TOMLs — the `--profiles` default |
| `profiles.d/` | `Lifetime::Persistent` pattern registrations | runtime-registered figure profiles |
| `fields.d/` | `Lifetime::Persistent` field-set registrations | field-set TOMLs |
| `dead_zones.d/` | `PersistDeadZones` / persistent zone registrations | `DeadZone` TOMLs incl. `enabled` |
| `spells.d/` | persistent spell registrations + `TrainSpell` | `Spell` TOMLs |
| `hands.d/` | persistent handprint registrations | `HandProfile` TOMLs |
| `sets.d/` | persistent set registrations | `TangibleSet` TOMLs |
| `completion.toml` | `--completion-*` defaults / edits | `CompletionConfig` file |

## Semantics

- **Reload order**: each `*.d` directory loads like a profile dir —
  every `*.toml` merges after the builtins/static files; load errors
  collect and warn, never abort.
- **`unpersist`**: unregistering a *persistent* registration deletes its
  store file — the store stays a mirror of the live set, not a log.
- **`PersistDeadZones`** writes the engine's live zone set to
  `dead_zones.d/` — the explicit save for session-created zones; dead
  zones are the one registration whose live state (incl. `enabled`)
  round-trips.
- **Adopted profiles**: a `ClaimProfile` on a static or foreign
  registration doesn't move files — ownership is runtime state, the
  store tracks the object only.

## The other persistence paths

Two files don't come from registrations:

- `profiles/` — the static `--profiles` registry you manage by hand
  (or `--train` writes into).
- `completion.toml` — the completion config the `--completion-*` flags
  override; edits via `setCompletion` apply live but don't write back.
