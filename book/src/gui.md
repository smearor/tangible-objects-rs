# GUI

`--gui` runs a daemon-embedded GTK4 visualization — the crate
`tangible-objects-gtk`, feature-gated. Not a remote client: the
engine/device loop runs in-process on a background thread and the GTK
main loop renders the shared state — zero-latency event flow,
fullscreen on the touch surface itself.

`--filter --gui` adds the suppression proxy to the same device loop:
the thread grabs the device (`EVIOCGRAB`) and emits the forwarded
stream on a uinput clone — detection and rendering still see the raw
stream, while the compositor (and the GUI's own cards) only receive
contacts the proxy lets through. `--headless` starts the window
hidden; `SetGuiVisible` toggles it afterwards over any interface —
that's how the packaged `tangible-objectsd` user service runs.

## Runtime structure

```mermaid
flowchart LR
    subgraph GUI["GTK main loop"]
        DA["DrawingArea<br/>cairo draw_func ~30 fps"]
        CB["control bar<br/>overlay"]
        SS["SharedState<br/>(Mutex)"]
        DA --> SS
        CB --> SS
    end
    subgraph EV["evdev thread"]
        DEV["/dev/input/eventX"] --> ENG["engine loop<br/>same as --live"]
        ENG --> SS
        ENG --> HOOKS["GuiHooks<br/>drain commands · interfaces · train"]
    end
    SS -.->|"visible / rotation"| WIN["window state"]
```

- `run_gui` spawns the evdev thread, builds the fullscreen
  `ApplicationWindow` (`DrawingArea` + control bar `Overlay`) and calls
  `app.run_with_args(&["tangible-objects"])` — only argv[0] is passed,
  so GTK never sees daemon flags.
- A ~30 fps `glib::timeout_add_local` tick queues redraws and syncs
  `SharedState.visible` into the window.
- **Esc** exits.

## GuiHooks — the crate boundary

The crate never links the daemon; the embedding daemon injects its
plumbing:

| Hook | Daemon function | Purpose |
|------|-----------------|---------|
| `spawn_interfaces` | `modes::spawn_interfaces` | GraphQL/MCP/D-Bus on the `EngineHandle` |
| `drain_control_commands` | `modes::drain_control_commands` | `ControlCommand`s on the device loop — receives the loop's `FilterProxy` so proxy-scoped commands reach the pipeline |
| `sync_stages` | `modes::sync_stages` | keep the proxy's tangible stages in sync with pattern scopes |
| `feed_watchdog` | `sd_notify::PollWatchdog` | `WATCHDOG=1` once per poll iteration under `Type=notify` units |
| `status_of_session` | `modes::status_of_session` | console/status text |
| `effective_calibration` | `modes::effective_calibration` | device-profile vs. `ABS_INFO` |
| `register_profile` | `modes::register_profile_hook` | save a trained figure |

## Rendering state

| Option / command | Type | Effect |
|------------------|------|--------|
| `--display-rotation <0\|90\|180\|270>` | `DisplayRotation` | quarter-turn of evdev positions in the mm→px mapping — matches a rotated desktop session; runtime: `setDisplayRotation` |
| `--background-alpha <0-100>` | `BackgroundAlpha` | opacity of the `.surface-bg` canvas layer — lower lets the desktop show through; control-bar button cycles presets |
| `--headless` / `SetGuiVisible` | bool | window starts hidden / show & hide it at runtime without restarting |
| `--dead-zones-visible` | bool | dead-zone overlay: dashed red circle + name per zone |
| `--edge-margin-visible` | bool | edge-margin overlay: bands + dashed border where edge-ghost contacts are ingest-filtered |
| `--fields-visible` | bool | field-set overlay: dashed semi-transparent regions incl. window-anchored sets in screen mm |
| `--ruler-visible` | bool | pixel ticks left, millimeter ticks bottom |
| `--positions-visible` | bool | `x_mm,y_mm \| x_px,y_px` labels at touches, tangible centers, field centers |
| `--touch-passthrough` | bool | touches fall through to the desktop except the control bar — Wayland only; startup flag puts the window in the layer-shell `Overlay` layer |
| `--filter-mode <mode>` | `FilterMode` | initial suppression policy — honored by the proxy whenever one runs (`--filter`, `--filter --gui`); display state otherwise |
| `showMessage` | string | large centered overlay text; empty clears — scripted training instructions |

The window background is transparent at application priority so the
canvas alpha actually reveals the desktop; pending partial-spawn
tangibles render dimmed.

## Control bar

Bottom overlay: **mode toggle** (live ↔ training), **name entry**,
**save-profile** button (writes `profiles/<name>.toml` via the
`register_profile` hook), **alpha cycle** button, status label. All
strings come from Fluent (`i18n/{de,en}/tangible-objects-gtk.ftl`).

## Why not a remote client

The GUI mode exists to debug and train *on the surface itself* — the
same machine, the same engine loop, no transport. Remote apps use the
[Interfaces](interfaces.md) instead: [clients](clients.md) connect over
GraphQL/D-Bus/MCP and render their own state.
