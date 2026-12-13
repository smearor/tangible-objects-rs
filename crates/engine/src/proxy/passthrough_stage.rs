use tangible_objects_model::FieldSet;
use tangible_objects_model::FilterMode;
use tangible_objects_model::FrameCount;
use tangible_objects_model::SlotSet;
use tangible_objects_model::TouchPointSlot;

use super::stage::Stage;
use super::stage_frame::StageFrame;
use super::stage_metrics::StageMetrics;

/// Marks contacts inside `passthrough`-policy field sets
/// (FIELD_SET_PASSTHROUGH.md).
///
/// Owns no suppression view - `suppresses`/`was_suppressed` always
/// report `false`; the slots this stage marks bypass the boundary's
/// guarded withholding instead ([`EmitBoundary::finish`] consumes them
/// via [`Stages::passthrough_slots`]). Occupancy tracking stays with
/// the engine's `FieldTracker`, which sees every set regardless of
/// policy.
///
/// Ordering vs suppression: the boundary drops suppressed events
/// before the passthrough check applies, so a contact inside both a
/// `suppress` set and a `passthrough` set is still suppressed
/// (safety-first precedence).
#[derive(Debug)]
pub(crate) struct PassthroughStage {
    /// Registered passthrough sets - the `set_fields` broadcast keeps
    /// only `policy == Passthrough` ones here.
    sets: Vec<FieldSet>,
    /// Slots inside a passthrough field this frame - rebuilt by
    /// `classify`.
    passthrough: SlotSet,
    /// Per-stage counters - updated in `classify`.
    metrics: StageMetrics,
}

impl PassthroughStage {
    /// Creates a passthrough stage with no sets - the daemon syncs
    /// them.
    pub fn new() -> Self {
        Self {
            sets: Vec::new(),
            passthrough: SlotSet::default(),
            metrics: StageMetrics::default(),
        }
    }
}

impl Default for PassthroughStage {
    fn default() -> Self {
        Self::new()
    }
}

impl Stage for PassthroughStage {
    fn mode(&self) -> FilterMode {
        FilterMode::Immediate
    }

    fn stability_gate(&self) -> FrameCount {
        FrameCount::new(0)
    }

    /// Passthrough never suppresses - it unblocks.
    fn suppresses(&self, _slot: TouchPointSlot) -> bool {
        false
    }

    /// Passthrough never suppresses - it unblocks.
    fn was_suppressed(&self, _slot: TouchPointSlot) -> bool {
        false
    }

    /// No suppression view - the passthrough marking is consumed via
    /// [`Self::passthrough_slots`].
    fn suppressed_slots(&self) -> Box<dyn Iterator<Item = TouchPointSlot> + '_> {
        Box::new(std::iter::empty())
    }

    /// Slots currently inside a passthrough field.
    fn passthrough_slots(&self) -> Box<dyn Iterator<Item = TouchPointSlot> + '_> {
        Box::new(self.passthrough.iter().copied())
    }

    fn classify(&mut self, frame: &StageFrame<'_>) {
        let passthrough = frame.slots_where(|touch| {
            self.sets.iter().any(|set| {
                set.enabled
                    && set
                        .fields
                        .iter()
                        .any(|field| set.field_contains(field, touch))
            })
        });
        self.metrics
            .record_frame(&mut self.passthrough, passthrough);
    }

    fn release(&mut self, slot: TouchPointSlot) {
        self.passthrough.remove(&slot);
    }

    /// Replaces the stage's sets - keeps only `passthrough`-policy
    /// ones; the broadcast hands every stage the full registry.
    fn set_fields(&mut self, mut sets: Vec<FieldSet>) {
        sets.retain(|set| set.is_passthrough());
        self.sets = sets;
    }

    /// Marker - the pipeline creates the passthrough stage lazily via
    /// [`super::Pipeline::set_field_sets`].
    fn is_passthrough_stage(&self) -> bool {
        true
    }

    fn metrics(&self) -> &StageMetrics {
        &self.metrics
    }
}

#[cfg(test)]
mod tests {
    use super::super::stage::Stage;
    use super::PassthroughStage;
    use crate::proxy::stage_frame::StageFrame;
    use smearor_commons_geometry::Millimeters;
    use smearor_commons_geometry::Vec2;
    use tangible_objects_model::Field;
    use tangible_objects_model::FieldPolicy;
    use tangible_objects_model::FieldSet;
    use tangible_objects_model::FrameCount;
    use tangible_objects_model::Region;
    use tangible_objects_model::SlotSet;
    use tangible_objects_model::TouchPoint;
    use tangible_objects_model::TouchPointSlot;
    use tangible_objects_model::TrackingId;

    fn set(policy: FieldPolicy, suppress: bool, enabled: bool) -> FieldSet {
        FieldSet {
            name: "set".into(),
            window: None,
            stability: FrameCount::new(1),
            suppress,
            policy,
            enabled,
            fields: vec![Field {
                name: "cell".into(),
                shape: Region {
                    x_min: Millimeters::new(0.0),
                    y_min: Millimeters::new(0.0),
                    x_max: Millimeters::new(100.0),
                    y_max: Millimeters::new(100.0),
                }
                .into(),
            }],
        }
    }

    fn touch(slot: u32, x: f64, y: f64) -> TouchPoint {
        TouchPoint {
            slot: TouchPointSlot::new(slot),
            tracking_id: TrackingId::new(0),
            pos: Vec2::new(x, y),
        }
    }

    fn classify(stage: &mut PassthroughStage, touches: &[TouchPoint]) {
        let matched = SlotSet::default();
        stage.classify(&StageFrame {
            matched: &matched,
            touches: touches.into(),
        });
    }

    fn marked(stage: &PassthroughStage) -> Vec<TouchPointSlot> {
        stage.passthrough_slots().collect()
    }

    #[test]
    fn marks_inside_passthrough_set() {
        let mut stage = PassthroughStage::new();
        stage.set_fields(vec![set(FieldPolicy::Passthrough, false, true)]);
        classify(&mut stage, &[touch(0, 50.0, 50.0), touch(1, 200.0, 200.0)]);
        assert_eq!(marked(&stage), vec![TouchPointSlot::new(0)]);
    }

    #[test]
    fn ignores_suppress_policy_sets() {
        let mut stage = PassthroughStage::new();
        stage.set_fields(vec![set(FieldPolicy::Suppress, true, true)]);
        classify(&mut stage, &[touch(0, 50.0, 50.0)]);
        assert!(marked(&stage).is_empty());
    }

    #[test]
    fn disabled_set_marks_nothing() {
        let mut stage = PassthroughStage::new();
        stage.set_fields(vec![set(FieldPolicy::Passthrough, false, false)]);
        classify(&mut stage, &[touch(0, 50.0, 50.0)]);
        assert!(marked(&stage).is_empty());
    }

    #[test]
    fn never_suppresses() {
        let mut stage = PassthroughStage::new();
        stage.set_fields(vec![set(FieldPolicy::Passthrough, false, true)]);
        classify(&mut stage, &[touch(0, 50.0, 50.0)]);
        assert!(!stage.suppresses(TouchPointSlot::new(0)));
        assert_eq!(stage.suppressed_slots().count(), 0);
    }
}
