# Metrics & Analysis

Two layers answer different questions: **`SessionMetrics`** counts live
recognition quality inside every `EngineSnapshot` — the stability
numbers; the **`tangible-objects-analysis` crate** explains *why*
matches fail, folding a recording offline into human-readable reports.

## SessionMetrics — live counters

Accumulated on every processed frame, published inside every snapshot,
readable and resettable over all interfaces.

```rust,ignore
pub struct SessionMetrics {
    pub frames: FrameCount,              // total processed frames
    pub tracked_frames: FrameCount,      // frames with ≥1 tracked tangible
    pub contacts: ContactCount,          // total contacts observed
    pub active_frames: FrameCount,       // frames where touches changed
    pub generic_frames: FrameCount,      // frames that ran generic matching
    pub candidates_tested: CandidateCount,
    pub slot_churn: HashMap<TouchPointSlot, ContactCount>,
    pub patterns: HashMap<PatternName, PatternMetrics>,
    pub dead_zones: HashMap<DeadZoneName, DeadZoneMetrics>,
    pub dead_zone_cohits: HashMap<(DeadZoneName, DeadZoneName), FrameCount>,
    pub tangible_count: TangibleCount,   // distinct identities ever tracked
}
```

### Reading the numbers

| Metric | Meaning |
|--------|---------|
| `tracked_frames / frames` | uptime — how long anything was recognized |
| `tangible_count` | re-ID churn: how often the same figure expired and re-spawned; `1` = never re-identified |
| `patterns[name]` | counters per pattern name — `"FM4"` vs `"FM4 (partial)"` stay separate |
| `exact` vs `partial_match_frames` | full matches vs. completion claims |
| `claimed_pins` | missing-pin completion activity |
| `slot_churn[slot]` | distinct tracking IDs per slot — pin flapping; `1` = rock-solid |
| `frames − generic_frames` | frames the skip-unchanged gate short-circuited |
| `candidates_tested` | combinations the generic pass evaluated — the spatial-clustering pruning ratio vs. raw C(touches, k) |
| `dead_zones[name]` | per-zone ghost stats ([Dead Zones](tangibles/dead_zones.md)) |
| `dead_zone_cohits` | per-frame pair co-hits — near-zero on two busy zones = alternating ghost |

| Interface | Read | Reset |
|-----------|------|-------|
| GraphQL | `metrics` (JSON) | `resetMetrics` |
| MCP | `get_metrics` | `reset_metrics` |
| D-Bus | `metrics` | `reset_metrics` |

Reset drops counters to zero from the next frame; the emptied metrics
publish immediately.

### Scripted test series

`show_message` + `reset_metrics` + `metrics` scripts a full series
without artifacts — the overlay (GUI) or stdout (headless) instructs,
the metrics quantify:

```text
show_message "Place Holzklotz2"  →  user places  →  reset_metrics
→  user moves for N s  →  metrics  →  uptime, churn, match split
```

## Offline analysis — `--analyze <rec.jsonl>`

The `tangible-objects-analysis` crate loads a `.jsonl` recording into
typed `FrameRecord`s — the same model types that serialize it — and
renders reports. `Recording::load` version-gates each line (`"v": 1`)
and tolerates unknown fields.

```mermaid
flowchart LR
    JSONL["&lt;base&gt;.jsonl"] -->|Recording::load| FR["FrameRecord[]"]
    DIR["profiles/"] --> PB["PatternSet"]

    FR --> U["Utilization"]
    FR --> D["Deviation"]
    FR --> T["Tolerance"]
    FR --> F["Flappy"]
    FR --> C["Collision"]
    FR --> S["Scoring"]
    FR --> M["MlReport"]
    FR --> DS["Dataset export"]
    PB --> SIM["Similarity<br/>(profiles only)"]
    PB --> D

    U & D & T & F & C & S & M --> AR["AnalysisReport<br/>analyze_recording"]
    AR --> IF["GraphQL · D-Bus · MCP"]
```

| Report | Question answered |
|--------|-------------------|
| `UtilizationReport` | how much configured tolerance does each distance index consume — p50/p95/p99/max per index, false negatives via labels |
| `DeviationReport` | per-index mean/max/p99 + blocker/sole-blocker histograms — *which pin pair kills the match*; `Candidates` mode folds the recording, `Contacts` re-evaluates the best-fitting subset per frame |
| `ToleranceReport` | `p99[i] × 1.25` per index — data-justified `tolerances[]` as a TOML snippet |
| `FlappyReport` | tracking-id lifetime histogram, dropout gaps, partial-share |
| `CollisionReport` | which foreign patterns explain labeled geometry — collided frames + required tolerances |
| `SimilarityReport` | `--similarity <dir>`: which subsets of one figure satisfy another's fingerprint — the phantom-collision surface, profiles only |
| `ScoringReport` | τ-sweep with recall/precision — where the acceptance threshold sits |
| `MlReport` | `LogisticBaseline` vs. `score ≤ 1.0` on a deterministic hold-out |
| `AnalysisReport` | the bundle — `analyze_recording` over GraphQL/D-Bus/MCP |

`--export-dataset <rec.jsonl>` writes the labeled candidate features as
`<stem>.dataset.jsonl` for offline classification work.

## Which tool for which question

| Question | Tool |
|----------|------|
| how stable is figure X during motion? | `metrics` — uptime, churn, match split |
| *why* did the match fail across the session? | `DeviationReport` — `--analyze` / `analyze_recording` |
| *why* at frame 641 specifically? | `.jsonl` — `candidates[].deviations` at that line |
| config A vs. B? | `metrics` after `reset_metrics` |
