# MCP

`--mcp-listen` exposes the daemon as an **MCP server** — tools for
operations, `tangible://` resources for read snapshots. The agent-facing
surface: a host can query the table, register objects and drive the GUI
without a GraphQL client.

## Transport

| Mode | Use |
|------|-----|
| streamable HTTP (`/mcp`) | `--mcp-listen <addr>` — the daemon's axum server |
| stdio | direct embedding — MCP hosts that spawn the process |

## `tangible://` resources

Read-only snapshots, the MCP counterpart of the snapshot queries:

| URI | Content |
|-----|---------|
| `tangible://tangibles` | live `TrackedTangible` roster |
| `tangible://touch-points` | last frame's contacts |
| `tangible://sets` | tangible object sets + active flag |
| `tangible://profiles` | registered + static profiles |
| `tangible://field-sets` | active field sets |
| `tangible://seats` | seat sessions + seats |
| `tangible://recording` | recording status |
| `tangible://message` | the `showMessage` overlay text |

## Tools

Tools mirror the mutation/query surface in snake_case: `list_tangibles`,
`touch_points`, `get_pose`, `list_profiles`, `device_info`,
`recording_status`, `recording_artifact`, `get_metrics`,
`reset_metrics`, `get_completion`, `set_completion`,
`set_filter_mode`, `register_stage`, `unregister_stage`,
`register_pattern`, `update_profile`, `unregister_pattern`,
`register_field_set`, `unregister_field_set`, `register_dead_zone`,
`unregister_dead_zone`, `register_spell`, `unregister_spell`,
`register_hand_profile`, `unregister_hand_profile`, `unregister_owner`,
`start_recording`, `stop_recording`, `set_record_label`,
`train_profile`, `train_spell`, `show_message`, the `set_*` display
flags, seat ops (`claim_seat_session`, `add_seat`, `update_seat`,
`remove_seat`, `release_seat_session`) and analysis
(`analyze_recording`, `analyze_similarity`).

- `register_*` tools take the object payload (TOML/JSON shape of the
  model type), `owner` and `lifetime` like the other interfaces —
  results serialize the same typed unions.
- `recording_artifact` is restricted to `*.jsonl`/`*.evtest`/
  `*.dataset.jsonl` paths without `..` — a deliberate read boundary.

## When to pick MCP

- The consumer is an **agent or orchestrator** that already speaks MCP —
  the daemon becomes one of its tools.
- Snapshot reads dominate — `tangible://` resources are cheaper than
  maintaining a subscription when you only poll.
- You want **stdio embedding**: spawn the daemon as a child process and
  speak MCP without any port.
