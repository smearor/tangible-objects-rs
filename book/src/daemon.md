# Daemon

The `tangible-objects` binary owns the device loop: it opens the evdev
surface, runs the engine, publishes frames into the runtime hub and
spawns whichever interfaces you enable. One flag selects the **mode**,
all other options configure it.

## What's inside

- **[Modes](daemon/modes.md)**: `--live`, `--record`, `--replay`,
  `--filter`, `--train`, `--gui` and the device-less analysis modes.
- **[Devices](daemon/devices.md)**: enumeration, profile matching and
  auto-detection — how `--device` resolves when omitted.
- **[Runtime Store](daemon/store.md)**: the `*.d` directories where
  `persistent` registrations survive a restart.

## The loop

```mermaid
flowchart LR
    classDef dev fill: #1e1e1e, stroke: #00a1e4, stroke-width: 2px, color: #ffffff
    classDef eng fill: #00a1e4, stroke: #ffffff, stroke-width: 2px, color: #ffffff
    classDef hub fill: #89fc00, stroke: #333333, stroke-width: 2px, color: #000000
    classDef out fill: #dc0073, stroke: #ffffff, stroke-width: 2px, color: #ffffff

    DEV["/dev/input/event*"]:::dev --> LOOP["device loop<br/>poll + drain commands"]:::eng
    LOOP -->|"RawEvent"| ENG["Engine::process<br/>→ EngineFrame"]:::eng
    ENG -->|"publish"| HUB["EngineRuntime<br/>snapshot + broadcast"]:::hub
    CC["mpsc ControlCommands<br/>from all interfaces"]:::out -.-> LOOP
    HUB --> GQL["GraphQL"]:::out
    HUB --> DBUS["D-Bus"]:::out
    HUB --> MCP["MCP"]:::out
```

- The loop **polls** the device fd and drains the `ControlCommand` mpsc
  every iteration — registration and config apply even while the
  surface is idle.
- `Engine::process` returns one `EngineFrame` per `SYN_REPORT`; the
  runtime folds it into the snapshot and broadcasts the derived events.
- Interfaces never touch the loop — they hold an `EngineHandle` and
  translate ([Architecture](architecture.md)).

## Interface flags

| Option | Value | Notes |
|--------|-------|-------|
| `--graphql-listen <addr>` | `127.0.0.1:8080` | GraphQL endpoint + GraphiQL on `GET /` |
| `--mcp-listen <addr>` | `127.0.0.1:8090` | MCP streamable HTTP on `/mcp` |
| `--dbus` | flag | `org.tangibleobjects.Engine1` on the session bus |

All three may run in parallel ([Interfaces](interfaces.md)).

## Common options

| Option | Value | Applies to |
|--------|-------|------------|
| `--device <path>` | `/dev/input/eventX` | device modes (auto-detect otherwise) |
| `--profiles <dir>` | dir | static pattern registry (default `profiles/`) |
| `--device-profiles <dir>` | dir | extra `DeviceProfile` TOMLs merged after builtins |
| `--edge-filter-mm <mm>` | f64 | drop ghost contacts near panel borders |
| `--zone <x0,y0,x1,y1>` | mm rect | masked zone, repeatable |
| `--fields <file\|dir>` | path | startup occupancy field sets |
| `--dead-zones-visible` / `--edge-margin-visible` / `--fields-visible` / `--ruler-visible` / `--positions-visible` / `--seats-visible` | bool | overlay defaults (`--gui`) |
| `--display-rotation <0\|90\|180\|270>` | deg | quarter-turn on evdev positions before rendering |
| `--background-alpha <0-100>` | % | GUI canvas fill opacity |
| `--touch-passthrough` | bool | touches fall through to the desktop except on GUI elements (Wayland) |
| `--no-import-slots` | flag | skip importing kernel MT slot state at startup |
