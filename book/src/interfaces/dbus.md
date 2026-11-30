# D-Bus

`--dbus` publishes `org.tangibleobjects.Engine1` on the **session**
bus — no TCP port, permissions follow the bus policy. Methods mirror
the GraphQL surface in snake_case; per-kind signals carry the event
stream.

## Methods

The operation surface matches GraphQL 1:1 — queries
(`list_tangibles`, `touch_points`, `get_pose`, `sets`,
`list_profiles`, `device_info`, `recording_status`, `metrics`,
`completion`, `message`), mutations (`register_pattern`,
`update_profile`, `unregister_pattern`, `register_field_set`,
`register_dead_zone`, `register_spell`, `register_hand_profile`,
`unregister_*`, `set_filter_mode`, `set_completion`, `reset_metrics`,
`show_message`, recording control, `train_profile`, `train_spell`,
seat ops, `set_*` display flags) and stage scope calls
(`register_stage`, `unregister_stage`).

- `register_*` calls read the caller's **unique bus name** from the
  message header when `owner` is empty — the daemon watches
  `NameOwnerChanged` and drops the caller's session registrations on
  exit (automatic cleanup, no heartbeat needed).
- Registration rejections surface as `fdo::Error` carrying the
  `RegistrationError` message — the same kinds as the typed GraphQL
  union, flattened into an error string.

## Signals

| Signal | Payload |
|--------|---------|
| `tangible_added` / `tangible_moved` / `tangible_removed` | serialized `TrackedTangible` |
| `touch_points_updated` | (touches ride the snapshot) |
| `set_added` / `set_removed` / `object_*` | `setId` + `TrackedTangible` |
| `field_placed` / `field_lifted` / `field_count_changed` | set + field names + count |
| `lifecycle_event` | `LifecycleEvent` as a **JSON string** — one signal for every session fact |

`lifecycle_event` is the efficient subscription: one match rule
catches every registration, config and recording change — parse the
JSON into `tangible_objects_model::LifecycleEvent` (or the flat
`TangibleEvent` shape).

## Conventions

- Structured types use `zvariant::Type` signatures; `device_info`/
  `recording_status` return key-value lists for bus-native tooling.
- Session bus only — no system bus, no TCP. Applications on the same
  desktop session share the daemon without ports.
