# Filter Proxy

`--filter` makes recognized tangibles invisible to the operating system
while the daemon keeps tracking them internally — a figure on the table
stops being a ghost mouse. The proxy grabs the physical device, runs a
staged suppression pipeline and emits the filtered stream on a uinput
clone.

## Data path

```mermaid
flowchart LR
    classDef dev fill: #1e1e1e, stroke: #00a1e4, stroke-width: 2px, color: #ffffff
    classDef eng fill: #00a1e4, stroke: #ffffff, stroke-width: 2px, color: #ffffff
    classDef out fill: #dc0073, stroke: #ffffff, stroke-width: 2px, color: #ffffff
    classDef os fill: #89fc00, stroke: #333333, stroke-width: 2px, color: #000000

    A["/dev/input/eventX<br/>physical touchscreen"]:::dev -->|"EVIOCGRAB"| B["FilterProxy<br/>engine + suppression"]:::eng
    B -->|"filtered stream"| C["uinput clone<br/>VirtualTouchscreen"]:::os
    C --> D["libinput<br/>compositor / apps"]:::os
    B -.->|"poses, matches, touches"| E["interfaces<br/>GraphQL / D-Bus / MCP"]:::out
```

1. `TouchDevice::open` resolves effective calibration (device-profile
   override wins over `ABS_INFO` — [Devices](daemon/devices.md)).
2. `VirtualTouchscreen::create` clones the device 1:1 (name, `InputId`,
   axes, keys) and forces `INPUT_PROP_DIRECT` — libinput treats it as a
   touchscreen.
3. `device.grab()` (`EVIOCGRAB`) — every other consumer of the physical
   device stops receiving events.
4. Per `SYN_REPORT` frame the engine classifies contacts; the
   **pipeline** emits the filtered stream on the clone.

## What's inside

- **[Pipeline](proxy/pipeline.md)**: the stage chain — tangible, edge,
  zone, field stages and named scopes.
- **[Suppression](proxy/suppression.md)**: `FilterMode` policies,
  stability gating, legacy modes, consumed slots.
- **[Setup](proxy/setup.md)**: `EVIOCGRAB`/uinput permissions and the
  udev rule.

## Control plane

The filter loop polls the device fd (250 ms) and drains control
commands every iteration — `SetFilterMode` applies even while the
screen is idle:

```text
set_filter_mode(mode: "guarded", stability: 3)              # MCP
setFilterMode(mode: GUARDED, stability: 3)                  # GraphQL
set_filter_mode("guarded", 3)                               # D-Bus
set_filter_mode("guarded", 3, "game")                       # scoped to stage "game"
```

`stage` narrows the policy change to one pipeline stage (`None` =
broadcast to all tangible stages) — the scoped-suppression model in
[Pipeline](proxy/pipeline.md).

## Why an app cares

- **With `--filter`, recognized contacts never tap the UI** — chess
  pieces stop moving the cursor; your app owns the surface via the
  interfaces instead of fighting desktop input.
- **Scoped stages** let two apps coexist: `"game"` patterns suppress
  through the game stage's policy while `"tools"` patterns suppress
  through theirs — one daemon, independent policies.
- **Suppressed ≠ invisible**: the engine tracks everything regardless;
  suppression only decides what the *OS* sees.
