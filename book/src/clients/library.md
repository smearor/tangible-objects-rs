# Client Library

`tangible-objects-client` is the typed GraphQL client —
`tangible-objects-cli` and `-tui` build on it, and it's the dependency
your application takes for the full schema surface, typed end to end.

```toml
[dependencies]
tangible-objects-client = { git = "https://github.com/smearor/tangible-objects-rs.git" }
tangible-objects-model  = { git = "https://github.com/smearor/tangible-objects-rs.git" }
```

## Key properties

- **Compile-time checked documents**: `cynic` query fragments verify
  against `crates/graphql/schema.graphql` at build time — no
  hand-written query strings, schema drift fails compilation.
- **Subscriptions** run `graphql-transport-ws` over a raw
  `tokio-tungstenite` socket (`ws/` module).
- **No serde duplication**: responses deserialize directly into
  `tangible-objects-model` types — `TrackedTangible`, `FieldSet`,
  `TangibleEvent`.

## Connect

```rust,ignore
use tangible_objects_client::Endpoint;
use tangible_objects_client::GraphQLClient;

let endpoint = Endpoint::resolve(None); // flag > env > client.toml > default
let client = GraphQLClient::new(endpoint)?;
```

`Endpoint::resolve(flag_value)` precedence:

1. `--endpoint` argument (callers pass their CLI flag through)
2. `TANGIBLE_ENDPOINT` environment variable
3. `client.toml` config file
4. built-in default `http://127.0.0.1:8080/graphql`

## Layout

| Module | Content |
|--------|---------|
| `queries/` | `tangibles`, `touches`, `sets`, `profiles`, `device`, `recording`, `completion`, `metrics`, `message`, `field_sets`, `seat_sessions`, `analysis` |
| `mutations/` | `filter`, `stage`, `pattern`, `field_set`, `dead_zone`, `spell`, `hand`, `seat`, `recording`, `training`, `completion`, `metrics`, `message`, `gui` |
| `subscriptions/` | `events` (`eventStream`), `tangibles`, `fields` |
| `ws/` | `graphql-transport-ws` connection, operation and message framing |
| `endpoint.rs` / `config.rs` | endpoint resolution + `client.toml` |
| `error.rs` | `ClientError` |

## Typed results

Registration mutations return the unions so callers switch on
`RejectionKind` instead of parsing error strings:

```rust,ignore
use tangible_objects_model::Lifetime;
use tangible_objects_model::Owner;
use tangible_objects_model::RegisterFieldSetResult;

match client
    .register_field_set(&set, Some(&Owner::new("tangibles-chess")), Lifetime::Session)
    .await?
{
    RegisterFieldSetResult::Registered(_) => Ok(()),
    RegisterFieldSetResult::Rejected(r) => Err(DaemonError::Rejected {
        kind: r.kind,
        reason: r.reason,
    }),
}
```

## Errors

`ClientError` covers the transport layers: `Http`/`Ws` for transport,
`Graphql` for server-side errors, `Subscription`/`Protocol` for stream
faults, `Decode` for payload mismatches, `FieldNotFound` for empty
selections, `NoData` for missing payloads. Consumers typically project
them onto a narrower app error (transport vs. rejection vs.
unavailable).
