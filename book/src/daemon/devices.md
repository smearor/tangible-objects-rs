# Devices

How the daemon finds its input device: enumeration, profile matching
and the calibration every position depends on.

## Registry

`DeviceRegistry::builtin()` parses the compiled-in profiles
(`crates/model/devices/*.toml`); `registry.with_dir(dir)` merges every
`*.toml` of `--device-profiles <dir>` after the builtins. Load failures
never abort — they collect into `registry.errors` and print as
warnings, same convention as `ProfileDir`.

| Lookup | Order |
|--------|-------|
| `find_by_name` | exact, then case-insensitive (`--to <name>`) |
| `find_by_ids` | `vendor == && product ==` (auto-detection) |
| `resolve` | registry name, then TOML file path (`--convert-device --to`) |

## Enumeration

`TouchDevice::enumerate()` opens `/dev/input/event0..31` and records
each node's `input_id()`: vendor/product IDs, kernel name and whether
the `ABS_MT_SLOT` axis exists (protocol type B = real multitouch).
`--list` prints them:

```text
/dev/input/event3: SiS HID Touch Controller [0457:11dc] [Multitouch]
```

The shown IDs are exactly what goes into a new `DeviceProfile` TOML.

## Auto-detection

With `--device` omitted, the live modes call `detect(&registry)`: every
enumerated multitouch node is matched against `find_by_ids`; exactly
one hit binds it, ambiguity or no hit fails with the candidates listed.
`--gui` requires an explicit `--device` — visualization is bound to a
known panel.

## Calibration

A `DeviceProfile` carries the axis→millimeter mapping (`width_mm`,
`height_mm` and the axis ranges). At open the effective calibration
resolves:

1. the `DeviceProfile`'s calibration (registry or `--device-profiles`), wins over
2. the kernel's `ABS_INFO` resolution → mm derivation.

Every `Vec2<Millimeters>` the engine and interfaces report comes from
that mapping — raw axis values never cross the domain boundary
([Domain Model](../domain_model.md)).
