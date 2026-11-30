# Architecture

`tangible-objects` is a mono-workspace split into three layers: a shared
**domain model**, the **detection engine + runtime hub** that owns the
device loop, and **interface / consumer crates** that translate the hub
into wire protocols and front-ends.

```mermaid
graph BT
    classDef model fill: #1e1e1e, stroke: #00a1e4, stroke-width: 2px, color: #ffffff
    classDef core fill: #00a1e4, stroke: #ffffff, stroke-width: 2px, color: #ffffff
    classDef iface fill: #89fc00, stroke: #333333, stroke-width: 2px, color: #000000
    classDef app fill: #dc0073, stroke: #ffffff, stroke-width: 2px, color: #ffffff
    classDef tool fill: #f5b700, stroke: #333333, stroke-width: 2px, color: #000000

    model["tangible-objects-model<br/><small>domain types, serde, no engine deps</small>"]:::model
    engine["tangible-objects-engine<br/><small>detection · tracking · proxy</small>"]:::core
    runtime["tangible-objects-runtime<br/><small>EngineHandle: events · snapshot · commands</small>"]:::core
    graphql["tangible-objects-graphql"]:::iface
    dbus["tangible-objects-dbus"]:::iface
    mcp["tangible-objects-mcp"]:::iface
    gtk["tangible-objects-gtk<br/><small>embedded --gui</small>"]:::iface
    analysis["tangible-objects-analysis<br/><small>offline reports</small>"]:::tool
    daemon["tangible-objects (daemon binary)"]:::app
    client["tangible-objects-client"]:::tool
    cli["tangible-objects-cli"]:::app
    tui["tangible-objects-tui"]:::app

    engine --> model
    runtime --> engine
    runtime --> model
    graphql --> runtime
    dbus --> runtime
    dbus --> engine
    mcp --> runtime
    mcp --> model
    gtk --> runtime
    gtk --> model
    analysis --> model
    daemon --> engine
    daemon --> runtime
    daemon --> gtk
    client --> model
    cli --> client
    tui --> client
```

| Crate | Role | Depends on |
| ----- | ---- | ---------- |
| `tangible-objects-model` | Domain types: `TrackedTangible`, `TangiblePattern`, `FieldSet`, `DeadZone`, `Spell`, `Seat`, `DomainEvent`, `SessionMetrics` | `smearor-commons-*`, `serde` |
| `tangible-objects-engine` | Consumes `RawEvent`s, detects tangibles/fields/spells, emits `EngineFrame`/`EngineEvent`; hosts the filter `Pipeline` | `model` |
| `tangible-objects-runtime` | Event hub: `broadcast<DomainEvent>`, `watch<EngineSnapshot>`, `mpsc<ControlCommand>`; publishes `EngineHandle` | `engine`, `model` |
| `tangible-objects-graphql` | GraphQL query/mutation/subscription via axum + async-graphql; `schema.graphql` is checked in | `runtime`, `engine`, `model` |
| `tangible-objects-dbus` | `org.tangibleobjects.Engine1` on the session bus; methods + per-kind signals | `runtime`, `engine`, `model` |
| `tangible-objects-mcp` | MCP tools + `tangible://` resources (stdio, streamable HTTP) | `runtime`, `model` |
| `tangible-objects-gtk` | Daemon-embedded GTK4 visualization (`--gui`) — shares state in-process, not a remote client | `runtime`, `model`, `floating-board`, `smearor-commons-*` |
| `tangible-objects-analysis` | Offline `.jsonl` reports: deviations, tolerances, flappy, similarity | `model` |
| `tangible-objects` (daemon) | Binary; owns the device loop, publishes frames, spawns the interface servers | all of the above |
| `tangible-objects-client` | Typed `cynic` GraphQL client — queries, mutations, `graphql-transport-ws` subscriptions | `model` |
| `tangible-objects-cli` / `-tui` | Scriptable CLI and terminal dashboard on the client library | `client`, `model` |

## The frame pipeline

Everything the interfaces serve derives from one loop: raw evdev events
in, `EngineFrame` out, `DomainEvent`s broadcast.

```mermaid
flowchart LR
    classDef dev fill: #1e1e1e, stroke: #00a1e4, stroke-width: 2px, color: #ffffff
    classDef eng fill: #00a1e4, stroke: #ffffff, stroke-width: 2px, color: #ffffff
    classDef run fill: #89fc00, stroke: #333333, stroke-width: 2px, color: #000000
    classDef out fill: #dc0073, stroke: #ffffff, stroke-width: 2px, color: #ffffff

    EVDEV["/dev/input/event*"]:::dev -->|"RawEvent<br/>type · code · value"| ASM["frame assembly<br/>SYN_REPORT boundary"]:::eng
    ASM --> TZ["dead-zone + edge-ghost<br/>ingest filter"]:::eng
    TZ --> TRK["tracker<br/>incumbent re-match on owned slots"]:::eng
    TRK --> GEN["generic matcher<br/>fingerprint candidates"]:::eng
    GEN --> FRM["EngineFrame<br/>touches · matches · tracked · hits"]:::run

    FRM --> SNAP["watch → EngineSnapshot<br/>tangibles · fields · metrics"]:::out
    FRM --> EV["broadcast → DomainEvent<br/>TANGIBLE_* · FIELD_* · SET_*"]:::out
    FRM --> SETS["SetTracker<br/>TOS-* actions"]:::out
    CC["mpsc → ControlCommand<br/>register · configure · train"]:::out -.-> ASM
```

- **The model is the contract.** Interface payloads deserialize directly
  into `model` types — `TrackedTangible`, `FieldSet`, `TangibleEvent` — so
  the client crate needs no shadow types.
- **The engine is pure ingest.** `Engine::process` takes one `RawEvent`,
  returns `Option<EngineFrame>` per `SYN_REPORT`; it never touches a
  socket, file or bus.
- **The runtime decouples loop from interfaces.** The daemon's device
  thread publishes; GraphQL/D-Bus/MCP servers only hold an
  `EngineHandle` — a lagging subscriber cannot stall detection.
- **Interfaces are thin translators.** All three map to the same
  operation surface ([Interfaces](interfaces.md)) — what changes is
  transport and serialization, never semantics.

## Interface endpoints

The daemon can expose three interfaces in parallel, each enabled by a
CLI flag:

- **GraphQL** (`--graphql-listen <addr>`): axum server on its own thread
  and tokio runtime. Routes: `GET /` (GraphiQL IDE), `POST /graphql`
  (queries and mutations), `GET /graphql` (WebSocket subscriptions).
- **D-Bus** (`--dbus`): service `org.tangibleobjects.Engine1` on the
  session bus. No TCP port.
- **MCP** (`--mcp-listen <addr>`): axum server on its own thread and
  tokio runtime. Route: `/mcp` (streamable HTTP transport), plus stdio
  for direct embedding.

GraphQL and MCP are two fully independent HTTP servers: each binds its
own `TcpListener` on its own address and port. Enabling both with the
same address fails with *address already in use*. No authentication —
bind LAN interfaces only in trusted networks.
