# Clients

Three front-ends ship in the workspace, all on the same typed client
library — `tangible-objects-client` speaks GraphQL only, so a remote
consumer needs `--graphql-listen` on the daemon.

## What's inside

- **[Client Library](clients/library.md)**: `GraphQLClient` — typed
  queries, mutations and `graphql-transport-ws` subscriptions with
  `cynic` documents verified against the checked-in schema.
- **[CLI](clients/cli.md)**: `tangible-objects-cli` — scriptable
  commands for every operation; the automation surface for test rigs.
- **[TUI](clients/tui.md)**: `tangible-objects-tui` — a terminal
  dashboard reading the same snapshot.

## The consumer pattern

A real consumer hides the interface behind a narrow trait so tests can
substitute a fake — `tangibles-chess` defines a `TangibleSource` whose
`GraphQlSource` impl wraps `GraphQLClient`:

```rust,ignore
pub trait TangibleSource {
    fn events(&self) -> Receiver<FieldEvent>;
    async fn device_info(&self) -> Result<DeviceInfo, DaemonError>;
    async fn register_field_set(&self, spec: &FieldSet) -> Result<(), DaemonError>;
    async fn unregister(&self) -> Result<(), DaemonError>;
}
```

The app's `connect` spawns a subscription pump task that projects
`TangibleEvent`s into the narrower app event type, applies the typed
`RegisterFieldSetResult` union instead of parsing errors, and keeps the
endpoint resolution in one place — the shape worth copying into your
own adapter.

| Client | Stack | Use when |
|--------|-------|----------|
| `tangible-objects-client` | `cynic` + `tokio-tungstenite` | any async Rust app |
| `tangible-objects-cli` | clap + client | scripts, CI, test rigs |
| `tangible-objects-tui` | ratatui + client | headless dashboards |
| — D-Bus binding | zbus | session-native apps |
| — MCP host | your agent framework | tool-using agents |
