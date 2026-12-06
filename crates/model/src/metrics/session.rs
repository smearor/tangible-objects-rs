use std::collections::HashMap;
use std::collections::HashSet;

use serde::Deserialize;
use serde::Serialize;
use smearor_commons_timing::FrameRate;

use crate::CandidateCount;
use crate::ContactCount;
use crate::DeadZoneHit;
use crate::DeadZoneName;
use crate::FrameCount;
use crate::PatternMatch;
use crate::PatternName;
use crate::TangibleCount;
use crate::TangibleId;
use crate::TouchSet;

use crate::TouchPointSlot;
use crate::TrackedSet;
use crate::TrackingId;

use super::DeadZoneMetrics;
use super::PatternMetrics;

/// Accumulated recognition metrics of a session.
///
/// Folded over every published frame; readable through the snapshot and
/// all interfaces (`metrics`/`reset_metrics`). The counters replace the
/// ad-hoc analysis previously run on `.jsonl` recordings - uptime,
/// re-ID churn, match quality and per-slot contact stability.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionMetrics {
    /// Total frames processed.
    pub frames: FrameCount,
    /// Frames with at least one tracked tangible (uptime numerator).
    pub tracked_frames: FrameCount,
    /// Total touch contacts observed.
    pub contacts: ContactCount,
    /// Frames where the touch set changed (activity measure).
    pub active_frames: FrameCount,
    /// Frames that ran the generic matching pass
    /// (SKIP_UNCHANGED.md): `frames - generic_frames` is the
    /// idle-skip count - the gate's observability.
    pub generic_frames: FrameCount,
    /// Candidate combinations evaluated by generic matching over the
    /// session (SPATIAL_CLUSTERING.md): the pruning ratio is this count
    /// versus the unpruned C(touches, k) per pattern.
    pub candidates_tested: CandidateCount,
    /// Distinct tracking IDs observed per slot - counts pin flapping
    /// (`1` = perfectly stable contact).
    pub slot_churn: HashMap<TouchPointSlot, ContactCount>,
    /// Per-pattern counters keyed by pattern name.
    pub patterns: HashMap<PatternName, PatternMetrics>,
    /// Per-dead-zone counters keyed by zone name - ghost-spot
    /// observability (hit recency, radius fitting, flapping). A
    /// zone's entry appears on its first observed hit.
    #[serde(default)]
    pub dead_zones: HashMap<DeadZoneName, DeadZoneMetrics>,
    /// Frames each zone pair was hit together - `cohits[a][b]` is
    /// the co-occurrence count. `1 - cohits / min(hits_a, hits_b)`
    /// near 1 is the alternating-ghost signature: two spots firing
    /// often but never simultaneously - likely one ghost wandering
    /// between them.
    #[serde(default)]
    pub dead_zone_cohits: HashMap<DeadZoneName, HashMap<DeadZoneName, FrameCount>>,
    /// Distinct tangible identities ever tracked (churn numerator).
    pub tangible_count: TangibleCount,
    /// Instantaneous publish rate, sampled over the last ~130 ms
    /// window (`None` until enough frames arrived).
    pub fps: Option<FrameRate>,
    /// Lifetime mean publish rate since the last `reset`
    /// (`None` until enough frames arrived).
    pub avg_fps: Option<FrameRate>,

    /// Internal: slots' tracking-ID sets (source of `slot_churn`).
    #[serde(skip)]
    slot_ids: HashMap<TouchPointSlot, HashSet<TrackingId>>,
    /// Internal: distinct IDs seen (source of `tangible_count`).
    #[serde(skip)]
    seen_ids: HashSet<TangibleId>,
    /// Internal: distinct IDs per pattern name (source of
    /// `PatternMetrics::tangible_count`).
    #[serde(skip)]
    pattern_ids: HashMap<PatternName, HashSet<TangibleId>>,
}

/// One published frame's metric inputs - everything
/// [`SessionMetrics::record`] folds, grouped so the call stays
/// readable. Fields mirror the `EngineFrame`/`publish` values the
/// caller carries.
#[derive(Debug, Clone)]
pub struct ObservedFrame<'a> {
    /// Active contacts at frame end (post-filter), sorted by slot.
    pub touches: TouchSet<'a>,
    /// Pattern matches detected in this frame.
    pub matches: &'a [PatternMatch],
    /// Tracked tangibles live on this frame.
    pub tracked: TrackedSet<'a>,
    /// Whether the frame's touch set changed - `true` when it
    /// produced a `TouchPointsUpdated` event.
    pub touches_changed: bool,
    /// Whether the generic matching pass ran this frame
    /// (`EngineFrame::ran_generic`).
    pub ran_generic: bool,
    /// Candidate combinations the generic pass evaluated
    /// (`EngineFrame::candidates_tested`).
    pub tested: CandidateCount,
    /// Per-zone attribution of contacts observed inside dead zones
    /// (`EngineFrame::dead_zone_hits`).
    pub dead_zone_hits: &'a [DeadZoneHit],
}

impl SessionMetrics {
    /// Folds one published frame into the counters.
    pub fn record(&mut self, frame: ObservedFrame<'_>) {
        let ObservedFrame {
            touches,
            matches,
            tracked,
            touches_changed,
            ran_generic,
            tested,
            dead_zone_hits,
        } = frame;
        self.frames += 1;
        if !tracked.is_empty() {
            self.tracked_frames += 1;
        }
        if touches_changed {
            self.active_frames += 1;
        }
        if ran_generic {
            self.generic_frames += 1;
        }
        self.candidates_tested += tested;
        self.contacts += ContactCount::from(touches.len());

        for touch in touches {
            self.slot_ids
                .entry(touch.slot)
                .or_default()
                .insert(touch.tracking_id);
        }
        self.slot_churn = self
            .slot_ids
            .iter()
            .map(|(slot, ids)| (*slot, ContactCount::from(ids.len())))
            .collect();

        for tangible in tracked {
            self.seen_ids.insert(tangible.id);
            let entry = self
                .patterns
                .entry(tangible.pattern_name.clone())
                .or_default();
            entry.tracked_frames += 1;
            let new_id = self
                .pattern_ids
                .entry(tangible.pattern_name.clone())
                .or_default()
                .insert(tangible.id);
            if new_id {
                entry.tangible_count =
                    TangibleCount::new(self.pattern_ids[&tangible.pattern_name].len() as u64);
            }
        }
        self.tangible_count = TangibleCount::new(self.seen_ids.len() as u64);

        for pattern_match in matches {
            let entry = self
                .patterns
                .entry(pattern_match.pattern_name.clone())
                .or_default();
            if pattern_match.is_partial() {
                entry.partial_match_frames += 1;
            } else {
                entry.exact_match_frames += 1;
            }
            entry.claimed_pins += ContactCount::from(pattern_match.claimed_indices.len());
            if let Some(score) = pattern_match.score {
                entry.match_score_total += score.as_f64();
                entry.scored_frames += 1;
            }
        }

        // Dead-zone attribution: every hit names the zone the
        // contact fell into (enabled or not - a disabled zone
        // observes). Contact-level counters fold per hit; the
        // frame-level counters (hit recency, transitions,
        // co-occurrence) fold once per hit zone.
        let mut hit_names: HashSet<DeadZoneName> = HashSet::new();
        for hit in dead_zone_hits {
            hit_names.insert(hit.zone.clone());
            self.dead_zones
                .entry(hit.zone.clone())
                .or_default()
                .record_contact(hit);
        }
        let tracked_live = !tracked.is_empty();
        for name in &hit_names {
            self.dead_zones
                .entry(name.clone())
                .or_default()
                .record_frame(self.frames, tracked_live);
        }
        for (name, entry) in self.dead_zones.iter_mut() {
            if !hit_names.contains(name) {
                entry.record_miss();
            }
        }
        // Alternating-ghost detection: count the frames two zones
        // were hit together. `1 - cohits/min(hits_a, hits_b)` near 1
        // is one ghost wandering between the spots, never in both.
        let names: Vec<&DeadZoneName> = hit_names.iter().collect();
        for (index, name) in names.iter().enumerate() {
            for other in &names[index + 1..] {
                *self
                    .dead_zone_cohits
                    .entry((*name).clone())
                    .or_default()
                    .entry((*other).clone())
                    .or_default() += 1;
                *self
                    .dead_zone_cohits
                    .entry((*other).clone())
                    .or_default()
                    .entry((*name).clone())
                    .or_default() += 1;
            }
        }
    }

    /// Resets all counters (e.g. at the start of a new test series).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::ObservedFrame;
    use super::SessionMetrics;
    use crate::DEFAULT_SPAWN_STABILITY;
    use crate::DeadZoneHit;
    use crate::DeadZoneName;
    use crate::FrameCount;
    use crate::PatternId;
    use crate::PatternMatch;
    use crate::PinPositions;
    use crate::RefIndices;
    use crate::TangibleId;
    use crate::TouchPoint;
    use crate::TouchPointSlot;
    use crate::TrackedTangible;
    use crate::TrackingId;
    use smearor_commons_geometry::Millimeters;
    use smearor_commons_geometry::RotationRad;
    use smearor_commons_geometry::Vec2;

    fn touch(slot: u32, id: i32) -> TouchPoint {
        TouchPoint {
            slot: TouchPointSlot::new(slot),
            tracking_id: TrackingId::new(id),
            pos: Vec2::new(0.0, 0.0),
        }
    }

    fn matcher(partial: bool) -> PatternMatch {
        PatternMatch {
            pattern_id: PatternId::new(1),
            pattern_name: "fig".into(),
            center: Vec2::new(0.0, 0.0),
            rotation_rad: RotationRad::new(0.0),
            touch_indices: vec![0].into(),
            correspondence: RefIndices::default(),
            ref_points: None,
            partial,
            claimed_indices: Default::default(),
            spawn_stability: DEFAULT_SPAWN_STABILITY,
            score: None,
        }
    }

    fn tracked(id: u32) -> TrackedTangible {
        TrackedTangible {
            id: TangibleId::new(id),
            pattern_id: PatternId::new(1),
            pattern_name: "fig".into(),
            center: Vec2::new(0.0, 0.0),
            rotation_rad: RotationRad::new(0.0),
            pins: PinPositions::default(),
            pending: false,
            pending_frames: FrameCount::new(0),
            spawn_stability: DEFAULT_SPAWN_STABILITY,
            frames_since_match: FrameCount::new(0),
        }
    }

    #[test]
    fn accumulates_uptime_churn_and_matches() {
        let mut metrics = SessionMetrics::default();
        metrics.record(ObservedFrame {
            touches: (&[touch(0, 1)]).into(),
            matches: &[matcher(false)],
            tracked: (&[tracked(0)]).into(),
            touches_changed: true,
            ran_generic: true,
            tested: 10.into(),
            dead_zone_hits: &[],
        });
        metrics.record(ObservedFrame {
            touches: (&[touch(0, 9)]).into(),
            matches: &[matcher(true)],
            tracked: (&[tracked(0)]).into(),
            touches_changed: true,
            ran_generic: true,
            tested: 5.into(),
            dead_zone_hits: &[],
        });
        metrics.record(ObservedFrame {
            touches: (&[]).into(),
            matches: &[],
            tracked: (&[]).into(),
            touches_changed: false,
            ran_generic: false,
            tested: 0.into(),
            dead_zone_hits: &[],
        });

        assert_eq!(metrics.frames, FrameCount::new(3));
        assert_eq!(metrics.tracked_frames, FrameCount::new(2));
        assert_eq!(metrics.active_frames, FrameCount::new(2));
        assert_eq!(metrics.generic_frames, FrameCount::new(2));
        assert_eq!(metrics.candidates_tested.as_u64(), 15);
        assert_eq!(metrics.contacts.as_u32(), 2);
        assert_eq!(metrics.tangible_count.as_u64(), 1);
        assert_eq!(metrics.slot_churn[&TouchPointSlot::new(0)].as_u32(), 2);
        let pattern = &metrics.patterns[&"fig".into()];
        assert_eq!(pattern.tracked_frames, FrameCount::new(2));
        assert_eq!(pattern.exact_match_frames, FrameCount::new(1));
        assert_eq!(pattern.partial_match_frames, FrameCount::new(1));

        metrics.reset();
        assert_eq!(metrics.frames, FrameCount::new(0));
        assert!(metrics.patterns.is_empty());
    }

    /// Dead-zone hits fold per zone: recency, suppression, offsets
    /// and transitions accumulate; a hit pair lands in the
    /// co-occurrence map; miss frames close the hit run.
    #[test]
    fn accumulates_dead_zone_hits() {
        let hit = |zone: &str, id: i32, offset: f64, suppressed: bool| DeadZoneHit {
            zone: zone.into(),
            contact: TouchPoint {
                slot: TouchPointSlot::new(0),
                tracking_id: TrackingId::new(id),
                pos: Vec2::new(0.0, 0.0),
            },
            offset: Millimeters::new(offset),
            suppressed,
        };
        let mut metrics = SessionMetrics::default();
        metrics.record(ObservedFrame {
            touches: (&[]).into(),
            matches: &[],
            tracked: (&[tracked(0)]).into(),
            touches_changed: false,
            ran_generic: false,
            tested: 0.into(),
            dead_zone_hits: &[hit("a", 1, 4.0, true), hit("b", 2, 2.0, false)],
        });
        metrics.record(ObservedFrame {
            touches: (&[]).into(),
            matches: &[],
            tracked: (&[]).into(),
            touches_changed: false,
            ran_generic: false,
            tested: 0.into(),
            dead_zone_hits: &[hit("a", 1, 6.0, true)],
        });
        metrics.record(ObservedFrame {
            touches: (&[]).into(),
            matches: &[],
            tracked: (&[]).into(),
            touches_changed: false,
            ran_generic: false,
            tested: 0.into(),
            dead_zone_hits: &[],
        });

        let zone_a = &metrics.dead_zones[&DeadZoneName::new("a")];
        assert_eq!(zone_a.hit_frames.as_u64(), 2);
        assert_eq!(zone_a.first_hit_frame, Some(FrameCount::new(1)));
        assert_eq!(zone_a.last_hit_frame, Some(FrameCount::new(2)));
        assert_eq!(zone_a.contacts.as_u32(), 2);
        assert_eq!(zone_a.suppressed.as_u32(), 2);
        assert_eq!(zone_a.hits_while_tracked.as_u64(), 1);
        assert_eq!(zone_a.max_offset.as_f64(), 6.0);
        assert_eq!(zone_a.transitions.as_u32(), 2);
        let zone_b = &metrics.dead_zones[&DeadZoneName::new("b")];
        assert_eq!(zone_b.hit_frames.as_u64(), 1);
        assert_eq!(zone_b.suppressed.as_u32(), 0);
        assert_eq!(zone_b.transitions.as_u32(), 2);
        let a = DeadZoneName::new("a");
        let b = DeadZoneName::new("b");
        assert_eq!(metrics.dead_zone_cohits[&a][&b].as_u64(), 1);
        assert_eq!(metrics.dead_zone_cohits[&b][&a].as_u64(), 1);
    }
}
