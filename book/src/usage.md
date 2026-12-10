# Usage

How an application uses `tangible-objects`: run the daemon, connect over
an interface, register what you need, and consume the live event stream.
The walkthrough uses the typed Rust client — the same operations exist on
D-Bus and MCP for other stacks.

## Run the daemon

```bash
# Detection only - tangibles are tracked, touches still reach the OS:
tangible-objects --live --graphql-listen 127.0.0.1:8080

# Full setup for a tabletop app: filter proxy + all interfaces + GUI:
tangible-objects --filter --gui \
    --graphql-listen 127.0.0.1:8080 \
    --mcp-listen 127.0.0.1:8090 \
    --dbus \
    --profiles ~/.config/tangible-objects/profiles \
    --fields ~/.config/tangible-objects/fields/chess.toml
```

- `--live` tracks without suppressing touches; `--filter` additionally
  clones the device and suppresses recognized contacts ([Filter
  Proxy](proxy.md)). `--filter --gui` runs both in one process — the
  packaged `tangible-objectsd` user service uses exactly that with
  `--headless` (window hidden until `set_gui_visible`).
- Device-less development works too: `--replay --file fixture.evtest`
  replays a recorded raw stream deterministically — no table required.
- `--device` is optional for live modes; the registry auto-detects the
  panel ([Devices](daemon/devices.md)).

## Add the crates

```toml
[dependencies]
tangible-objects-client = { git = "https://github.com/smearor/tangible-objects-rs.git" }
tangible-objects-model  = { git = "https://github.com/smearor/tangible-objects-rs.git" }
```

`client` gives the typed GraphQL transport; `model` gives the domain
types everything serializes into — you will pattern-match on
`RegisterPatternResult`, `TangibleEvent` and friends.

## Connect and read

```rust,ignore
use tangible_objects_client::Endpoint;
use tangible_objects_client::GraphQLClient;

let endpoint = Endpoint::resolve(None);          // flag > env > client.toml > default
let client = GraphQLClient::new(endpoint)?;

for tangible in client.tangibles().await? {
    println!("{} @ ({:.1},{:.1}) rot {:.0}°",
        tangible.pattern_name,
        tangible.center.x,
        tangible.center.y,
        tangible.rotation_deg);
}
```

Endpoint resolution order: `--endpoint` argument → `TANGIBLE_ENDPOINT`
env → `client.toml` → `http://127.0.0.1:8080/graphql`.

## Register a tangible profile

Profiles can be runtime-registered instead of shipped as TOML. An owner
string ties the registration to your application; `lifetime` decides
whether it persists across daemon restarts:

```rust,ignore
use tangible_objects_model::Lifetime;
use tangible_objects_model::Owner;
use tangible_objects_model::ProfileFile;
use tangible_objects_model::RegisterPatternResult;

// Three pins, 50 mm legs — flat mm coordinates, tolerance in mm:
let file = ProfileFile::from_points("pawn", &[0.0, 0.0, 50.0, 0.0, 0.0, 50.0], 5.0);

match client
    .register_pattern(&file, Some(&Owner::new("tangibles-chess")), Lifetime::Persistent)
    .await?
{
    RegisterPatternResult::Registered(r) => println!("pattern id {}", r.pattern_id.as_u32()),
    RegisterPatternResult::Rejected(r) => eprintln!("rejected: {:?} {}", r.kind, r.reason),
}
```

Rejections are typed — `FINGERPRINT_COLLISION`, `PROFILE_ALREADY_OWNED`,
… — so an app can *adopt* or update instead of failing blind
([Registration](tangibles/registration.md)).

## Subscribe to events

```rust,ignore
use futures_lite::StreamExt;
use tangible_objects_model::EventKind;

let mut stream = Box::pin(client.event_stream(
    &[EventKind::TangibleAdded, EventKind::TangibleMoved, EventKind::TangibleRemoved],
    None, None, None,
).await?);

while let Some(event) = stream.next().await {
    let event = event?;
    if let Some(tangible) = event.tangible {
        println!("{:?} {}", event.kind, tangible.id.as_u64());
    }
}
```

Subscriptions are filtered server-side (`kinds`, `patternId`, `setId`,
`maxHz`); a `Lagged` event means the consumer fell behind — re-read the
snapshot and continue ([Events & Subscriptions](events.md)).

## Field sets: occupancy without training

Anonymous single-contact markers need no profile — declare a grid of
cells and get `FieldPlaced`/`FieldLifted`:

```rust,ignore
let set = toml::from_str::<FieldSet>(include_str!("../fields/chess.toml"))?;
client.register_field_set(&set, Some(&Owner::new("tangibles-chess")), Lifetime::Session).await?;

let mut fields = Box::pin(client.field_events(Some(&set.name)).await?);
```

A real consumer (`tangibles-chess`) hides the whole interface behind a
`TangibleSource` trait so tests can substitute a fake — recommended
shape ([Clients](clients.md)).

## Where to next

- [Domain Model](domain_model.md) — the vocabulary: frames, contacts,
  poses, events.
- [Tangibles](tangibles.md) — fingerprints, registration, tracking,
  dead zones.
- [Spells](spells.md) — drawn gestures and arming.
- [Interfaces](interfaces.md) — GraphQL/D-Bus/MCP in detail.
- [Daemon](daemon.md) — modes, flags, persistence.
