# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `tangible-objects service install [--now]` / `service uninstall`:
  systemd user-service lifecycle via `smearor-commons-daemon`'s
  `ServiceUnit` - writes `tangible-objectsd.service` under
  `systemd/user/` (`ExecStart` resolved from `current_exe`, `--filter`
  with auto-detected device, `SupplementaryGroups=input uinput`) and
  drives `systemctl --user daemon-reload`/`enable`/`disable`.
- `tangible-objectsd.service`: systemd user unit template (`Type=notify`,
  `WatchdogSec=30s`, `WantedBy=graphical-session.target`) for the
  `--filter` proxy daemon.
- Graceful shutdown: `SIGTERM`/`SIGINT` now end the `--live`, `--filter`
  and `--record` device loops cleanly (a background waiter flips a flag
  polled per loop turn; `--gui` exits from its waiter). `STOPPING=1` is
  sent to systemd before shutdown.

### Security

### Changed

- Runtime plumbing migrated to `smearor-commons` shared crates:
  `EngineRuntime`'s broadcast/watch/mpsc channel trio is now a
  `RuntimeHub<DomainEvent, EngineSnapshot, ControlCommand>`;
  `EngineHandle` delegates to a `RuntimeHandle` directly (the shared
  handle's manual `Clone` impl needs no `Clone` bound on
  `ControlCommand`).
- Shutdown/watchdog plumbing uses the shared building blocks:
  `smearor_commons_daemon::ShutdownFlag::spawn()` +
  `spawn_shutdown_exit()` for the signal wait, `sd_notify::PollWatchdog`
  for feeding in the synchronous device loops.
- `ControlCommand` reply channels use the shared
  `smearor_commons_daemon::Reply`/`ReplyReceiver` oneshot aliases
  (domain alias with `RegistrationError` default).
- Tracing init via `smearor_commons_daemon::init_tracing`; the daemon
  reports `READY=1` after interface spawn and feeds the systemd
  watchdog per device-loop iteration (`WatchdogSec` units only).
- Dependency upgrades: `toml` 1.2, `evdev` 0.13 (`InputEvent::new`
  takes raw `u16`s, `AbsoluteAxisType` → `AbsoluteAxisCode`,
  `VirtualDevice::builder()`), `zbus` 6.6 — zvariant was merged into
  zbus, so `Type`/`Signature`/`signature!` move to `zbus::*` and the
  `service`/`proxy` features are opt-in; `connection::Builder` is
  infallible until `build()`; `tabled` 0.22, `ratatui` 0.30 (draw
  errors are `B::Error`), `crossterm` 0.29.
- XDG path resolution via `smearor-commons-xdg`
  (`AppDirs::new("tangible-objects")`): daemon completion config +
  runtime store (`profiles.d`, `fields.d`, `dead_zones.d`, `spells.d`,
  `hands.d`), client `client.toml`, GTK `gui-cards.toml`.

### Removed

### Fixed

### Distribution

### Infrastructure
