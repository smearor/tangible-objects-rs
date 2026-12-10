//! Grabbed source device + suppression pipeline + uinput clone.

use std::collections::HashSet;

use evdev::InputEvent;
use smearor_commons_geometry::Millimeters;
use tangible_objects_model::CompletionMode;
use tangible_objects_model::FieldSet;
use tangible_objects_model::FilterMode;
use tangible_objects_model::FrameCount;
use tangible_objects_model::RawEvent;
use tangible_objects_model::Region;
use tangible_objects_model::StageName;

use super::LegacyMode;
use super::Pipeline;
use super::ScopeChanges;
use super::VirtualTouchscreen;
use super::stage_frame::ScopedMatches;
use crate::Engine;
use crate::EngineError;
use crate::EngineFrame;
use crate::TouchDevice;

/// The grabbed device → pipeline → uinput clone suppression surface
/// (FILTER_PROXY_VIRTUAL.md), shared by `--filter` and `--gui --filter`.
///
/// [`Self::create`] mirrors the source device's capabilities onto a
/// uinput clone and grabs the source exclusively (`EVIOCGRAB`) - from
/// that point the operating system receives only what
/// [`Self::finish_frame`] emits. The caller keeps ownership of the
/// [`TouchDevice`], pushes every raw event through [`Self::push`] and
/// closes each completed [`EngineFrame`] with [`Self::finish_frame`].
pub struct FilterProxy {
    /// Ordered suppression stages plus the shared emit boundary.
    pipeline: Pipeline,
    /// The uinput clone the filtered stream is emitted on.
    virtual_device: VirtualTouchscreen,
}

impl FilterProxy {
    /// Creates the clone from `device`'s capabilities and grabs the
    /// source device exclusively (`EVIOCGRAB`).
    pub fn create(device: &mut TouchDevice) -> Result<Self, EngineError> {
        let virtual_device = VirtualTouchscreen::create(device.inner())?;
        device.grab()?;
        Ok(Self {
            pipeline: Pipeline::new(),
            virtual_device,
        })
    }

    /// Buffers one source event for the current frame.
    pub fn push(&mut self, event: RawEvent) {
        self.pipeline.push(event);
    }

    /// Appends an edge stage: contacts within `margin` of the `surface`
    /// bounds are suppressed - ghost contacts some panels emit at the
    /// axis bounds.
    pub fn push_edge_stage(&mut self, margin: Millimeters, surface: Region) {
        self.pipeline.push_edge_stage(margin, surface);
    }

    /// Appends a zone stage: any contact inside one of `zones` is
    /// suppressed - play-area masking.
    pub fn push_zone_stage(&mut self, zones: Vec<Region>) {
        self.pipeline.push_zone_stage(zones);
    }

    /// Syncs the field stage's sets - `suppress`-enabled field sets
    /// suppress their contacts via the stage.
    pub fn set_field_sets(&mut self, sets: Vec<FieldSet>) {
        self.pipeline.set_field_sets(sets);
    }

    /// Claims or creates a tangible stage for `scope` (`RegisterStage`
    /// control command). Returns `true` when a stage was newly created.
    pub fn register_stage(&mut self, scope: StageName) -> bool {
        self.pipeline.register_stage(scope)
    }

    /// Removes the tangible stage for `scope` (`UnregisterStage`).
    /// Returns `true` when a stage was removed.
    pub fn unregister_stage(&mut self, scope: &StageName) -> bool {
        self.pipeline.unregister_stage(scope)
    }

    /// Syncs the tangible stages with the pattern scopes currently
    /// registered on the engine. Returns the applied changes - the
    /// caller reports them as lifecycle events.
    pub fn sync_scopes(&mut self, scopes: &HashSet<StageName>) -> ScopeChanges {
        self.pipeline.sync_scopes(scopes)
    }

    /// Switches the legacy single-touch event policy (`BTN_TOUCH`,
    /// `ABS_X`, `ABS_Y`).
    pub fn set_legacy_mode(&mut self, legacy: LegacyMode) {
        self.pipeline.set_legacy_mode(legacy);
    }

    /// Switches the suppression policy (`SetFilterMode` control
    /// command): `scope` `Some` applies it to the matching stage only,
    /// `None` broadcasts to all tangible stages. `stability` replaces
    /// the gate when `Some`.
    pub fn set_mode(
        &mut self,
        mode: FilterMode,
        stability: Option<FrameCount>,
        scope: Option<&StageName>,
    ) {
        self.pipeline.set_mode(mode, stability, scope);
    }

    /// Number of slots suppressed after the last [`Self::finish_frame`] -
    /// the union over all stages, including the stateless
    /// edge/zone/field stages.
    pub fn suppressed_count(&self) -> usize {
        self.pipeline.suppressed_slots().count()
    }

    /// Finishes the buffered frame: the frame's matches classify into
    /// per-scope suppression sets, consumed slots drop at the boundary
    /// and the merged stage decisions emit on the clone, ending in
    /// `SYN_REPORT`. Returns the emitted events - proxy recordings
    /// capture them as the output stream; [`Self::suppressed_count`]
    /// reports the merged stage decision afterwards.
    ///
    /// Only exact matches suppress - partial candidates carry a widened
    /// tolerance that would eat finger touches resembling a profile.
    /// Under `CompletionMode::Exact` a completed partial suppresses its
    /// matched *and* claimed slots. Spell gesture contacts are withheld
    /// like matched slots - a stroke in progress never reaches the
    /// virtual device (SPELLS.md's state-gated suppression).
    pub fn finish_frame(
        &mut self,
        engine: &Engine,
        frame: &EngineFrame,
    ) -> Result<Vec<InputEvent>, EngineError> {
        let completion_exact = engine.completion().mode == CompletionMode::Exact;
        let mut scoped = ScopedMatches::default();
        for matched in &frame.matches {
            if !matched.is_partial() || (completion_exact && !matched.claimed_indices.is_empty()) {
                let scope = engine
                    .pattern(matched.pattern_id)
                    .and_then(|pattern| pattern.stage.clone());
                scoped
                    .entry(scope)
                    .or_default()
                    .extend(matched.all_indices().map(|index| frame.touches[index].slot));
            }
        }
        scoped
            .entry(None)
            .or_default()
            .extend(frame.gesture_slots.iter().copied());
        let out =
            self.pipeline
                .finish_scoped(&scoped, (&frame.touches).into(), &frame.consumed_slots);
        self.virtual_device.emit(&out)?;
        Ok(out)
    }
}
