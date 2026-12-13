use tangible_objects_model::CandidateCount;
use tangible_objects_model::CandidateReport;
use tangible_objects_model::ContactCount;
use tangible_objects_model::DeadZoneHit;
use tangible_objects_model::PatternMatch;
use tangible_objects_model::SlotSet;
use tangible_objects_model::SpellMatched;
use tangible_objects_model::TouchPoint;

use super::EngineEvent;

/// Result of one completed input frame (`SYN_REPORT` boundary).
///
/// Returned by [`crate::Engine::process`] whenever a frame was evaluated.
#[derive(Debug, Clone)]
pub struct EngineFrame {
    /// All pattern matches detected in this frame.
    pub matches: Vec<PatternMatch>,
    /// Active touch points at frame end, sorted by slot.
    pub touches: Vec<TouchPoint>,
    /// Domain events produced by this frame (touch changes, tangible
    /// added/moved/removed), in emission order.
    pub events: Vec<EngineEvent>,
    /// Diagnostics: every candidate combination tested in this frame -
    /// empty unless the frame was produced by
    /// [`Engine::process_with_diagnostics`](crate::Engine::process_with_diagnostics).
    pub candidates: Vec<CandidateReport>,
    /// Whether the generic matching pass ran this frame
    /// (SKIP_UNCHANGED.md): `false` on idle-board frames where the
    /// contact set was unchanged, no spawn was pending and no matcher
    /// input changed.
    pub ran_generic: bool,
    /// Candidate combinations evaluated in this frame's generic pass -
    /// the pruning ratio is observable as this count versus the
    /// unpruned C(touches, k) per pattern (SPATIAL_CLUSTERING.md).
    pub candidates_tested: CandidateCount,
    /// Contacts on the input at frame start, before ingest
    /// filtering - the Sankey's stage-0 input count.
    pub incoming: ContactCount,
    /// Contacts dropped by edge-margin ghost filtering this frame.
    pub edge_filtered: ContactCount,
    /// Contacts dropped by dead-zone filtering this frame - the
    /// ingest-level suppression count (edge-margin ghosts excluded).
    pub dead_zone_filtered: ContactCount,
    /// Contacts withheld by `suppress`-enabled field sets this
    /// frame (on the post-filter touch set).
    pub field_suppressed: ContactCount,
    /// Contacts inside fields of `passthrough`-policy sets this
    /// frame (on the post-filter touch set) - they bypass
    /// intervention and reach the OS unfiltered; the Sankey's
    /// "field direct" flow counts them.
    pub field_passthrough: ContactCount,
    /// Per-zone attribution of the contacts the filter saw: every
    /// contact inside a zone's circle, on the post-edge touch set -
    /// for disabled zones too (they observe; their hit history
    /// answers "is the ghost still there"). A contact inside
    /// several zones appears once per zone. Feeds
    /// `SessionMetrics::dead_zones`.
    pub dead_zone_hits: Vec<DeadZoneHit>,
    /// Spells recognized on gesture-episode close this frame
    /// (SPELLS.md - empty on almost every frame).
    pub spell_matches: Vec<SpellMatched>,
    /// Slots inside an armed gesture episode (SPELLS.md's
    /// state-gated suppression) - the filter boundary withholds them
    /// from the virtual device like matched tangible slots.
    pub gesture_slots: SlotSet,
    /// Slots consumed by a spell dispatched this frame - the
    /// boundary drops their withheld events permanently instead of
    /// replaying the stroke onto the desktop.
    pub consumed_slots: SlotSet,
}
