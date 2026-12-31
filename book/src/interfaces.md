# Interfaces

Three interfaces expose the running daemon in parallel — each enabled by
its own flag and backed by the same `EngineHandle` (broadcast
`DomainEvent`s, `watch<EngineSnapshot>`, `mpsc<ControlCommand>`). The
GraphQL schema is the canonical surface: `schema.graphql` is checked in
and the client crate's `cynic` documents verify against it at compile
time.

| Interface | Enable | Transport | Endpoint |
|-----------|--------|-----------|----------|
| GraphQL | `--graphql-listen <addr>` | HTTP + WebSocket | `GET /` GraphiQL · `POST /graphql` queries+mutations · `GET /graphql` `graphql-transport-ws` subscriptions |
| MCP | `--mcp-listen <addr>` | streamable HTTP (`/mcp`) + stdio | tools + `tangible://` resources |
| D-Bus | `--dbus` | session bus | `io.smearor.TangibleObjects1` |
| smearor contract | `--gui` | session bus | `io.smearor.Surface1` on `io.smearor.tangible-objects` |

The smearor contract needs no flag: a `--gui` run registers
`io.smearor.Surface1` (`ClickThrough`, `ClickThroughRegion`,
`BackgroundOpacity`, `Hidden`) on the `GApplication`'s bus name so the
process manager can adopt and drive the surface. Writes funnel through
the same `ControlCommand`s the interfaces issue.

GraphQL and MCP are independent axum servers, each on its own thread and
tokio runtime — enabling both on the same address fails with *address
already in use*. **No authentication** — bind LAN addresses only where
trusted.

## What's inside

- **[GraphQL](interfaces/graphql.md)**: the typed query/mutation/
  subscription surface — `eventStream`, registration unions, the
  schema-driven client.
- **[D-Bus](interfaces/dbus.md)**: session-bus service, per-kind
  signals, owner defaults from the bus name.
- **[MCP](interfaces/mcp.md)**: tools and `tangible://` resources — the
  agent-facing surface.

## The operation surface at a glance

| Domain | GraphQL | MCP tool | D-Bus |
|--------|---------|----------|-------|
| Tangibles | `tangibles`, `touchPoints` | `list_tangibles`, `touch_points`, `get_pose` | same names |
| Sets | `sets` | `tangible://sets` | `sets` |
| Profiles | `profiles(owner?, staticOnly?)` | `list_profiles`, `tangible://profiles` | `list_profiles` |
| Field sets | `fieldSets` | `tangible://field-sets` | (snapshot) |
| Seats | `seatSessions`, `claimSeatSession`, `addSeat`, `updateSeat`, `removeSeat`, `releaseSeatSession` | `tangible://seats`, `claim_seat_session`, `add_seat`, `update_seat`, `remove_seat`, `release_seat_session` | same names |
| Registration | `registerPattern`, `updateProfile`, `unregisterPattern`, `registerFieldSet`, `unregisterFieldSet`, `registerDeadZone`, `unregisterDeadZone`, `registerSpell`, `unregisterSpell`, `registerHandProfile`, `unregisterHandProfile`, `unregisterOwner` | same snake_case | same names |
| Recording | `startRecording`, `stopRecording`, `setRecordLabel`, `recordingStatus`, `recordingArtifact` | same | same |
| Filter | `setFilterMode(mode, stability?, stage?)` | `set_filter_mode` | `set_filter_mode` |
| Stages | `registerStage`, `unregisterStage` | `register_stage`, `unregister_stage` | same |
| Training | `trainProfile`, `trainSpell` | `train_profile`, `train_spell` | same |
| Completion | `completion`, `setCompletion` | `get_completion`, `set_completion` | `completion`, `set_completion` |
| Metrics | `metrics`, `resetMetrics` | `get_metrics`, `reset_metrics` | `metrics`, `reset_metrics` |
| Message | `message`, `showMessage` | `show_message`, `tangible://message` | `message`, `show_message` |
| GUI | `setGuiVisible`, `setDisplayRotation`, `setDeadZonesVisible`, `setBackgroundAlpha`, `setEdgeMarginVisible`, `setFieldsVisible`, `setRulerVisible`, `setPositionsVisible`, `setSeatsVisible`, `setTouchPassthrough` | same snake_case | same |
| Analysis | `analyzeRecording`, `analyzeSimilarity` | `analyze_recording`, `analyze_similarity` | same |
| Events | `eventStream`, `tangibleEvents`, `fieldEvents` | `tangible://` snapshots (no stream) | per-kind signals + `lifecycle_event` |

The semantic surface is identical on all three — what changes is
transport and naming convention (camelCase GraphQL, snake_case MCP/
D-Bus). Pick by ecosystem: GraphQL for the typed Rust client and web
tooling, D-Bus for session-native Linux integration, MCP for agent
hosts.
