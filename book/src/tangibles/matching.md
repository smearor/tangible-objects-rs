# Matching

Matching answers: *which subset of this frame's contacts forms which
pattern?* It is position- and rotation-invariant because it compares
distance fingerprints, never coordinates.

## Pipeline

```mermaid
flowchart LR
    subgraph Frame
        TS["TouchSet<br/>frame contacts"]
    end
    subgraph Candidate
        CB["CombinationBuf<br/>selected indices"]
        CP["ClaimPool<br/>claimable remainder"]
    end
    TS -->|positions_of| PB["PointBuf → PointSet<br/>measured positions"]
    CB --> PB

    PB -->|distances| DIST["Distances<br/>sorted fingerprint"]
    TP["TangiblePattern<br/>sorted_distances · tolerance(s)"]
    DIST -->|deviations| DEV["Deviations<br/>per-index Δ"]
    TP --> DEV
    DEV -->|total| ME["MatchError<br/>ΣΔ - ranking"]
    DEV -->|score_of| MS["MatchScore<br/>max dev/tol ≤1 accepts"]
    TP -->|tolerances| MS

    MS & ME --> PM["PatternMatch<br/>touch_indices + claimed_indices"]
    CP -->|predict_missing claims| CI["ClaimedIndices"]
    CI --> PM

    Patterns["PatternBuf → PatternSet"] --> TP
```

Three `Millimeters` vectors stay distinct all the way down: `Distances`
(the sorted fingerprint), `Deviations` (fingerprint-index-parallel
delta) and `PatternTolerances` (per-index slots). A candidate folds
into `MatchError` (ranking) and `MatchScore` (acceptance, ≤ 1.0).

## Two passes per frame

1. **Incumbent re-match** — every tracked tangible tries its *own*
   bound slots first. It cannot be outscored by a competing composition;
   identity survives while the figure physically persists
   ([Tracking](tracking.md)).
2. **Generic match** — the remaining free slots are enumerated as
   candidates per pattern (pruned by spatial clustering), deviations are
   scored, the best non-conflicting set wins. Reserved slots of tracked
   incumbents are excluded, so a phantom made of borrowed pins cannot
   form.

## Partial matches

With `ref_points` present a pattern may match on `n−k` pins: the kept
pins' similarity transform predicts each missing pin's position, and
the prediction enters `claimed_indices` when a completion applies.
Whether the missing-pin estimate *claims* a real slot depends on the
completion config ([Tracking](tracking.md#missing-point-completion)).

- **Partial spawn**: only with `spawn_on_partial = true` — a reduced
  constellation can satisfy a foreign fingerprint, so *birth* is opt-in;
  incumbent re-matching never needs it.
- **`pending`**: a partial-spawned tangible reserves its slots but
  reports `pending = true` and no `TangibleAdded` until
  `spawn_stability` frames pass or an exact match confirms — consumers
  see the candidate in `tracked` but may treat it as unconfirmed.

## What you observe

| Signal | Meaning |
|---|---|
| `PatternMatch.touch_indices` | The frame-local contact indices that matched |
| `claimed_indices` | Slots *added* by missing-pin completion this frame |
| `MatchScore` | `max deviation / tolerance` — ≤1 accepts, quality metric for meters |
| `frames_since_match` | Streak of frames the incumbent failed to re-match — expiry budget |
| `metrics.candidates_tested` | Combinations the generic pass evaluated — pruning visibility |
| `slot_churn[slot]` | Distinct tracking IDs per slot — pin flapping diagnosis |
