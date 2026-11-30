# TUI

`tangible-objects-tui` is the terminal dashboard — a `ratatui` front-end
on the same client library, for watching a headless daemon without a
graphical surface.

## What it shows

- **Live tangibles** — the tracked roster with poses, rotations and
  `pending` markers, refreshing from the event subscription.
- **Contacts** — the frame's touch points.
- **Session metrics** — recognition counters (tracked frames, churn,
  candidates) for spotting flapping or idle skips at a glance.
- **Device + recording status** — which panel is bound and whether a
  recording is writing.

## Usage

```bash
tangible-objects-tui [--endpoint http://host:8080/graphql]
```

Same endpoint resolution as the CLI (`--endpoint` >
`TANGIBLE_ENDPOINT` > `client.toml` > localhost). It needs
`--graphql-listen` on the daemon — the TUI is a remote dashboard, not a
device tool.

The TUI is localized (`tangible-objects-tui.ftl`, Fluent) — labels
follow `LANGUAGE`/`LANG` like the embedded GUI
([i18n](../gui.md#localization)).
