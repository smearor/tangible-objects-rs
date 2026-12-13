use tangible_objects_model::FieldSet;
use tangible_objects_model::FilterMode;
use tangible_objects_model::FrameCount;
use tangible_objects_model::StageName;
use tangible_objects_model::TouchPointSlot;

use super::stage_frame::StageFrame;
use super::stage_metrics::StageMetrics;

/// One stage of the event pipeline (EVENT_PIPELINE.md).
///
/// A stage owns its suppression *policy* - which slots count as
/// suppressed this frame and how the decision evolves over frames -
/// while [`super::EmitBoundary`] owns the mechanism (dropping, retraction,
/// guarded withholding). The boundary merges the per-stage views through
/// this trait; `EmitBoundary::finish` is the only consumer.
pub(crate) trait Stage {
    /// The stage's suppression policy for mechanism merges - stages
    /// without a `FilterMode` concept report `Immediate` (always-on
    /// suppression with no gate).
    fn mode(&self) -> FilterMode;

    /// Consecutive matched frames before suppression - only meaningful
    /// for gated tangible stages; gateless stages report 0.
    fn stability_gate(&self) -> FrameCount;

    /// Whether `slot` is suppressed under this stage's policy right now -
    /// the check the boundary applies per event.
    fn suppresses(&self, slot: TouchPointSlot) -> bool;

    /// Raw suppressed-set membership - the guarded-release decision
    /// already knows the policy.
    fn was_suppressed(&self, slot: TouchPointSlot) -> bool;

    /// Currently suppressed slots - unioned by the boundary for
    /// retraction.
    fn suppressed_slots(&self) -> Box<dyn Iterator<Item = TouchPointSlot> + '_>;

    /// Slots inside a passthrough field set this frame - only the
    /// passthrough stage reports any; the default satisfies all
    /// suppression stages.
    fn passthrough_slots(&self) -> Box<dyn Iterator<Item = TouchPointSlot> + '_> {
        Box::new(std::iter::empty())
    }

    /// The pattern scope this stage's `matched` set covers
    /// (EVENT_PIPELINE.md phase 4): `None` = the general stage for
    /// untagged patterns. Positional stages ignore `matched` entirely -
    /// the default satisfies them. Returned by reference so the pipeline
    /// can key the scoped-match map without cloning the name per frame.
    fn scope(&self) -> &Option<StageName> {
        &None
    }

    /// Advances the stage's classification by one frame.
    fn classify(&mut self, frame: &StageFrame<'_>);

    /// Releases `slot` - a lifting contact frees it for a new tangible.
    fn release(&mut self, slot: TouchPointSlot);

    /// `SetFilterMode` propagation - only tangible stages carry a
    /// `FilterMode`; always-on stages ignore the command.
    fn set_mode(&mut self, _mode: FilterMode, _stability: Option<FrameCount>) {}

    /// Field-set propagation - only the field stage consumes it.
    fn set_fields(&mut self, _sets: Vec<FieldSet>) {}

    /// Marker for the field stage - the pipeline creates it lazily.
    fn is_field_stage(&self) -> bool {
        false
    }

    /// Marker for the passthrough stage - the pipeline creates it
    /// lazily when a `passthrough`-policy set arrives.
    fn is_passthrough_stage(&self) -> bool {
        false
    }

    /// Marker for tangible stages - scoped stage lifecycle
    /// (`StageRegistered`/`Unregistered`) applies to them only.
    fn is_tangible_stage(&self) -> bool {
        false
    }

    /// Whether this stage was claimed by `RegisterStage` - explicit
    /// stages survive `sync_scopes` garbage collection.
    fn is_explicit(&self) -> bool {
        false
    }

    /// Claims the stage as `RegisterStage`-driven.
    fn mark_explicit(&mut self) {}

    /// The stage's counters - per-stage metrics (phase 6).
    fn metrics(&self) -> &StageMetrics;
}
