# GraphQL

The canonical wire surface — `crates/graphql/schema.graphql` is checked
into the repository and the client crate's `cynic` documents verify
against it at compile time. Schema drift fails the build, not the
runtime.

## Endpoint

```bash
tangible-objects --graphql-listen 127.0.0.1:8080
```

| Route | Purpose |
|-------|---------|
| `GET /` | GraphiQL IDE — explore the schema live |
| `POST /graphql` | queries and mutations |
| `GET /graphql` | WebSocket subscriptions (`graphql-transport-ws`) |

## Shape

- **Queries** read the watch-published `EngineSnapshot` — `tangibles`,
  `touchPoints`, `sets`, `profiles`, `fieldSets`, `seatSessions`,
  `deviceInfo`, `metrics`, `recordingStatus`, `completion`, `message`
  and the GUI display flags.
- **Mutations** send `ControlCommand`s on the `mpsc` channel —
  registration, recording control, filter mode, stages, completion,
  metrics reset, GUI, training, seat-session ops. Commands that mutate
  registration return **typed unions**
  ([Registration](../tangibles/registration.md)).
- **Subscriptions** consume the `DomainEvent` broadcast —
  `eventStream(kinds, patternId?, setId?, maxHz?)` as the full surface,
  `tangibleEvents(patternId?)` and `fieldEvents(set?)` as presets
  ([Events & Subscriptions](../events.md)).

## The typed client

`tangible-objects-client` wraps this surface end to end — responses
deserialize directly into `tangible-objects-model` types, subscriptions
run the `graphql-transport-ws` protocol over raw `tokio-tungstenite`,
and every document is schema-checked at build
([Client Library](../clients/library.md)).

```rust,ignore
use tangible_objects_client::Endpoint;
use tangible_objects_client::GraphQLClient;

let client = GraphQLClient::new(Endpoint::resolve(None))?;
let tangibles = client.tangibles().await?;
let mut events = Box::pin(client.tangible_events(None).await?);
```

## Conventions

- camelCase operation names and field names.
- Input objects carry optional fields as nullable (`stage`, `owner`,
  `spawnStability`, …) — absent = daemon default.
- Enum values are `SCREAMING_SNAKE` (`FilterMode::GUARDED`,
  `EventKind::TANGIBLE_ADDED`, `RejectionKind::FIELDS_OVERLAP`).
- Positions serialize as flat numbers in millimeters
  (`center: [x, y]`), not as nested objects — matching the model's
  `flat_points` serde convention.
