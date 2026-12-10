# Packaging

The daemon ships as the Debian package `tangible-objectsd`: the binary
plus a systemd **user** unit that starts the filter proxy and all
interfaces with the graphical session — the GUI window stays hidden
until `set_gui_visible` is sent over any interface
([GUI](../gui.md)).

## Build the package

```bash
cargo install cargo-deb          # once
cargo deb -p tangible-objects
```

`cargo deb` builds the release binary and emits
`target/debian/tangible-objectsd_<version>-1_amd64.deb`. Runtime
dependencies (libgtk4, libadwaita, gtk4-layer-shell, …) resolve from
`$auto`; the layout comes from `[package.metadata.deb]` in
`crates/daemon/Cargo.toml` and the maintainer scripts/unit under
`crates/daemon/packaging/`.

```bash
sudo dpkg -i target/debian/tangible-objectsd_*.deb
```

## What the package installs

| Path | Content |
|------|---------|
| `/usr/bin/tangible-objects` | the daemon binary |
| `/usr/lib/systemd/user/tangible-objectsd.service` | the user unit |
| `/usr/lib/systemd/user-preset/50-tangible-objectsd.preset` | `enable` preset |

`postinst` runs `systemctl --global enable tangible-objectsd.service`
— the unit is enabled for every user via their
`graphical-session.target.wants` — and `deb-systemd-invoke --user
daemon-reload` so running user managers pick up the unit text (dpkg
does not reload user managers on its own). `postrm` removes the
global enablement and reloads again. Sessions already running at
install time pick the daemon up at next login, or immediately via:

```bash
systemctl --user start tangible-objectsd
```

## The user unit

```ini
[Unit]
PartOf=graphical-session.target
After=graphical-session.target

[Service]
Type=notify
NotifyAccess=main
WatchdogSec=30s
TimeoutStopSec=15s
ExecStart=/usr/bin/tangible-objects --filter --gui --headless --dbus \
    --graphql-listen 0.0.0.0:8080 --mcp-listen 0.0.0.0:8090
Restart=on-failure
RestartSec=1

[Install]
WantedBy=graphical-session.target
```

- **User unit, not a system daemon** — the GTK window needs a Wayland/
  X11 session, so the unit hangs off `graphical-session.target`: it
  starts with the desktop login and stops with it
  (`PartOf=`/`WantedBy=`/`After=`).
- **`--filter --gui --headless`** — the device loop grabs the
  touchscreen (`EVIOCGRAB`) and emits the forwarded stream on a uinput
  clone; GraphQL (`:8080`), MCP (`:8090`) and D-Bus are up; the window
  is hidden until `set_gui_visible`. The touchscreen auto-detects from
  the device registry — override with `--device /dev/input/eventN` if
  needed.
- **`Type=notify` + `WatchdogSec=30s`** — the daemon reports `READY=1`
  once the interfaces are up; the device loop feeds the watchdog per
  iteration (half the interval), so a stalled loop restarts the
  service.
- **Device access** — a user service runs with the login user's
  groups, so the user must be a member of `input` (and `uinput` where
  that group owns the node — [Proxy Setup](../proxy/setup.md)).
  `SupplementaryGroups=` is deliberately absent: an unprivileged
  `systemd --user` manager can only set groups the user already
  belongs to — anything else fails the service with exit
  `216/GROUP`.

## Operating it

```bash
systemctl --user status tangible-objectsd
journalctl --user -u tangible-objectsd -f
systemctl --user restart tangible-objectsd
```

Window on/off without restarting:

```bash
# GraphQL
curl -s http://127.0.0.1:8080/graphql \
    -d '{"query":"mutation { setGuiVisible(visible: true) }"}'
# MCP tool / D-Bus SetGuiVisible do the same.
```

## The CLI package

`tangible-objects-cli` builds the same way — no unit, no maintainer
scripts, just the binary:

```bash
cargo deb -p tangible-objects-cli
# installs /usr/bin/tangible-objects-cli
```

Ship it on machines that only drive a remote daemon (no
`tangible-objectsd` needed there): `--endpoint`, `TANGIBLE_ENDPOINT`
or `client.toml` pick the GraphQL URL
([CLI](../clients/cli.md)).

## Development install (no package)

`tangible-objects service install [--now]` writes the same unit shape
to `~/.config/systemd/user/` instead of `/usr/lib/systemd/user/` —
`ExecStart` resolves from the invoking binary, so dev builds and
`cargo install` binaries land correctly. `service uninstall` disables
and removes it. The packaged unit and the development unit share the
name `tangible-objectsd.service`: the packaged one lives at system
level (`--global` enable), the development one at user level — a
user-level unit shadows the system-level one for that user.
