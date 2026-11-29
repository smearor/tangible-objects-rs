use std::collections::HashSet;

use serde::Deserialize;
use serde::Serialize;
use smearor_commons_geometry::Fraction;
use smearor_commons_geometry::Millimeters;

use crate::ContactCount;
use crate::DeadZoneHit;
use crate::FrameCount;
use crate::TrackingId;

/// Accumulated runtime counters of one dead zone.
///
/// Folded over every published frame's hit list; keyed by zone name
/// in [`SessionMetrics::dead_zones`](super::SessionMetrics::dead_zones).
/// Answers the operational questions around a zone: how long the
/// ghost persists ([`Self::first_hit_frame`]/[`Self::last_hit_frame`]),
/// how tightly the radius may be drawn ([`Self::max_offset`],
/// [`Self::mean_offset`]), whether the zone sits inside the action
/// area ([`Self::hits_while_tracked`]) and whether the suppressed
/// spot is a steady stuck contact or a flapping one
/// ([`Self::hit_frames`], [`Self::transitions`], [`Self::id_churn`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeadZoneMetrics {
    /// Frames with at least one contact inside the zone.
    pub hit_frames: FrameCount,
    /// 1-based frame index of the first observed hit - `None` until
    /// a contact lands inside.
    #[serde(default)]
    pub first_hit_frame: Option<FrameCount>,
    /// 1-based frame index of the most recent hit - `frames -
    /// last_hit_frame` is the zone's silence age: how long the
    /// ghost has been absent.
    #[serde(default)]
    pub last_hit_frame: Option<FrameCount>,
    /// Cumulative contact-frames inside the zone - a frame with two
    /// contacts inside counts two.
    pub contacts: ContactCount,
    /// Contact-frames actually suppressed (zone `enabled`) - the
    /// ingest-drop count's per-zone attribution.
    pub suppressed: ContactCount,
    /// Hit-frames while at least one tangible was tracked - the
    /// danger gauge: a zone scoring high here sits inside the
    /// action area and eats contacts during play.
    #[serde(default)]
    pub hits_while_tracked: FrameCount,
    /// Hit↔miss transitions - the flapping counter (`0` = the zone
    /// was either always or never hit; high = intermittent ghost or
    /// a contact riding the boundary).
    #[serde(default)]
    pub transitions: ContactCount,
    /// Largest observed center→contact distance - the radius's
    /// lower bound: a zone must cover `max_offset` plus margin.
    pub max_offset: Millimeters,
    /// Sum of observed contact offsets - with `contacts`,
    /// [`Self::mean_offset`] tells how central the ghost sits
    /// inside its zone.
    pub offset_total: Millimeters,
    /// Distinct tracking IDs observed inside the zone - the re-ID
    /// churn (`1` = one continuous contact lifetime; high = the
    /// kernel keeps re-registering the spot).
    pub id_churn: ContactCount,
    /// Internal: the tracking-ID set `id_churn` is derived from.
    #[serde(skip)]
    tracking_ids: HashSet<TrackingId>,
    /// Internal: whether the zone was hit on the previous frame
    /// (transition detection).
    #[serde(skip)]
    was_hit: bool,
}

impl DeadZoneMetrics {
    /// Mean center→contact distance over all observed hits -
    /// `None` until the first hit.
    pub fn mean_offset(&self) -> Option<Millimeters> {
        (self.contacts.as_u32() > 0).then(|| self.offset_total / f64::from(self.contacts.as_u32()))
    }

    /// Hit-frames as a share of the session's `frames` ([`Fraction::ZERO`]
    /// while no frame ran): ≈1 = a permanent ghost, ≈0 = a zone that
    /// never fired - the releasability check.
    pub fn hit_rate(&self, frames: FrameCount) -> Fraction {
        if frames.as_u64() == 0 {
            return Fraction::ZERO;
        }
        Fraction::new(self.hit_frames.as_u64() as f64 / frames.as_u64() as f64)
    }

    /// Folds one observed contact into the contact-level counters.
    pub(crate) fn record_contact(&mut self, hit: &DeadZoneHit) {
        self.contacts += ContactCount::from(1u32);
        if hit.suppressed {
            self.suppressed += ContactCount::from(1u32);
        }
        self.max_offset = self.max_offset.max(hit.offset);
        self.offset_total = self.offset_total + hit.offset;
        self.tracking_ids.insert(hit.contact.tracking_id);
        self.id_churn = ContactCount::from(self.tracking_ids.len());
    }

    /// Folds the frame-level observation - called once per frame a
    /// contact sat inside the zone (`frame` = the session's 1-based
    /// frame index; `tracked` = a tangible was live).
    pub(crate) fn record_frame(&mut self, frame: FrameCount, tracked: bool) {
        self.hit_frames += 1;
        if self.first_hit_frame.is_none() {
            self.first_hit_frame = Some(frame);
        }
        self.last_hit_frame = Some(frame);
        if tracked {
            self.hits_while_tracked += 1;
        }
        if !self.was_hit {
            self.transitions += ContactCount::from(1u32);
        }
        self.was_hit = true;
    }

    /// Folds a miss frame - the hit→miss edge closes a hit run.
    pub(crate) fn record_miss(&mut self) {
        if self.was_hit {
            self.transitions += ContactCount::from(1u32);
        }
        self.was_hit = false;
    }
}

#[cfg(test)]
mod tests {
    use super::DeadZoneMetrics;
    use crate::DeadZoneHit;
    use crate::DeadZoneName;
    use crate::FrameCount;
    use crate::TouchPoint;
    use crate::TouchPointSlot;
    use crate::TrackingId;
    use smearor_commons_geometry::Fraction;
    use smearor_commons_geometry::Millimeters;
    use smearor_commons_geometry::Vec2;

    fn hit(zone: &str, id: i32, offset: f64, suppressed: bool) -> DeadZoneHit {
        DeadZoneHit {
            zone: DeadZoneName::new(zone),
            contact: TouchPoint {
                slot: TouchPointSlot::new(0),
                tracking_id: TrackingId::new(id),
                pos: Vec2::new(0.0, 0.0),
            },
            offset: Millimeters::new(offset),
            suppressed,
        }
    }

    /// Contact and frame folds accumulate offsets, recency and churn;
    /// `record_miss` closes a hit run into the transitions counter.
    #[test]
    fn accumulates_hits_offsets_and_transitions() {
        let mut metrics = DeadZoneMetrics::default();
        metrics.record_contact(&hit("z", 7, 3.0, true));
        metrics.record_contact(&hit("z", 7, 5.0, true));
        metrics.record_frame(FrameCount::new(1), true);
        metrics.record_frame(FrameCount::new(2), false);
        metrics.record_miss();
        metrics.record_contact(&hit("z", 9, 8.0, false));
        metrics.record_frame(FrameCount::new(4), false);

        assert_eq!(metrics.contacts.as_u32(), 3);
        assert_eq!(metrics.suppressed.as_u32(), 2);
        assert_eq!(metrics.hit_frames.as_u64(), 3);
        assert_eq!(metrics.first_hit_frame, Some(FrameCount::new(1)));
        assert_eq!(metrics.last_hit_frame, Some(FrameCount::new(4)));
        assert_eq!(metrics.hits_while_tracked.as_u64(), 1);
        assert_eq!(metrics.transitions.as_u32(), 3);
        assert_eq!(metrics.max_offset.as_f64(), 8.0);
        assert_eq!(metrics.mean_offset().map(|m| m.as_f64()), Some(16.0 / 3.0));
        assert_eq!(metrics.id_churn.as_u32(), 2);
        assert_eq!(metrics.hit_rate(FrameCount::new(4)), Fraction::new(0.75));
    }

    /// Empty metrics report no offset and a zero hit rate.
    #[test]
    fn empty_metrics_report_defaults() {
        let metrics = DeadZoneMetrics::default();
        assert_eq!(metrics.mean_offset(), None);
        assert_eq!(metrics.hit_rate(FrameCount::new(0)), Fraction::ZERO);
        assert_eq!(metrics.hit_rate(FrameCount::new(10)), Fraction::ZERO);
    }
}
