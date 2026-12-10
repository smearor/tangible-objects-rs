# CLI

`tangible-objects-cli` is the scriptable client — every operation on the
daemon, one binary, GraphQL-only (needs `--graphql-listen`).

```bash
tangible-objects-cli [--endpoint http://host:8080/graphql] [--json] <command>
```

Endpoint resolution: `--endpoint` > `TANGIBLE_ENDPOINT` > `client.toml`
> localhost default. `--json` emits raw payloads for `jq`/piping instead
of the line format.

## Commands

| Command | Maps to | Purpose |
|---------|---------|---------|
| `devices` | `deviceInfo` | device name + axis calibration |
| `status` | snapshot bundle | session overview: device, recording, metrics summary |
| `metrics [reset]` | `metrics` / `resetMetrics` | session metrics; `reset` between test series |
| `message [text]` | `message` / `showMessage` | set overlay text; omit to read |
| `tangibles` | `tangibles` | live tracked poses |
| `touches` | `touchPoints` | active contacts |
| `profiles list [--owner o] [--static-only]` | `profiles` | registered + static profiles |
| `profiles show <id>` | `profiles` | one profile by `PatternId` |
| `profiles register <file.toml> [--owner o] [--lifetime l]` | `registerPattern` | typed result union |
| `profiles update <id> <file.toml>` | `updateProfile` | replace geometry, keep the ID |
| `profiles delete <id>` | `unregisterPattern` | remove a registered pattern |
| `profiles unregister-owner <owner>` | `unregisterOwner` | drop every registration of an owner |
| `profiles train <name>` | `trainProfile` | daemon records a new profile |
| `field-sets list` / `register <file>` / `unregister <name>` | `fieldSets` / `registerFieldSet` / `unregisterFieldSet` | occupancy grids |
| `dead-zones …` | `registerDeadZone` / `unregisterDeadZone` | ghost-spot suppression |
| `spells register` / `unregister` / `train <name>` | `registerSpell` / `unregisterSpell` / `trainSpell` | gestures |
| `hands register` / `unregister` | `registerHandProfile` / `unregisterHandProfile` | handprints |
| `seats claim` / `add` / `update` / `remove` / `release` | seat session mutations | tabletop roster |
| `stages register <name>` / `unregister <name>` | `registerStage` / `unregisterStage` | pipeline scopes |
| `filter <mode> [--stability n] [--stage s]` | `setFilterMode` | `on` `off` `immediate` `gated` `guarded` `tangibles-only` |
| `gui show` / `gui hide` | `setGuiVisible` | show/hide the embedded window — daemon keeps running |
| `completion [--mode m] [--radius f] [--max-missing n] [--persist b]` | `completion` / `setCompletion` | read or patch the config |
| `record status` / `start <path>` / `stop` / `label` | `recordingStatus` / `startRecording` / `stopRecording` / `setRecordLabel` | session control — `<path>` is on the **daemon** host |
| `analyze recording <path>` / `similarity` / `artifact <path>` | `analyzeRecording` / `analyzeSimilarity` / `recordingArtifact` | offline reports |
| `watch [--kinds a,b] [--pattern-id p] [--set-id s] [--max-hz n] [--fields [set]] [--tangibles]` | `eventStream` | live domain event stream |

`watch` subscribes `eventStream` — `LAGGED` events print drop counts;
recovery is re-reading `status`/`tangibles`
([Events & Subscriptions](../events.md)).

## Typical workflows

```bash
# scripted training series on a headless daemon
tangible-objects-cli message "Place figure 10"
tangible-objects-cli metrics reset
tangible-objects-cli record start /tmp/run10 --label figur-10
tangible-objects-cli record stop
tangible-objects-cli metrics --json | jq '.patterns'

# watch a live event stream for one figure
tangible-objects-cli watch --tangibles --pattern-id 7
```
