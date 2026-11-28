use serde::Deserialize;
use serde::Serialize;

use crate::ContactCount;
use crate::FrameCount;
use crate::MatchScore;
use crate::TangibleCount;
use smearor_commons_geometry::Millimeters;

/// Per-pattern recognition counters of a session.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PatternMetrics {
    /// Frames in which at least one tangible of this pattern was tracked.
    pub tracked_frames: FrameCount,
    /// Distinct tangible identities this pattern spawned - `> 1` means
    /// expiry/re-add churn (the real re-identification measure).
    pub tangible_count: TangibleCount,
    /// Frames with an exact match for this pattern.
    pub exact_match_frames: FrameCount,
    /// Frames with a partial match for this pattern.
    pub partial_match_frames: FrameCount,
    /// Total pins claimed by missing-pin completion for this pattern.
    pub claimed_pins: ContactCount,
    /// Worst per-distance deviation of a winning exact match (only when
    /// the frame carried diagnostics).
    pub max_match_deviation: Option<Millimeters>,
    /// Sum of the winning matches' normalized scores
    /// (`max_i dev[i] / tolerance[i]`, `0` = perfect fit) over
    /// [`Self::scored_frames`] - [`Self::avg_score`] derives the mean.
    #[serde(default)]
    pub match_score_total: f64,
    /// Matched frames that carried a score - generic-matcher winners
    /// and scored continuation matches only.
    #[serde(default)]
    pub scored_frames: FrameCount,
}

impl PatternMetrics {
    /// The mean normalized match score (`0` = perfect, `1` = at the
    /// tolerance edge) over the scored frames - `None` while no scored
    /// frame exists.
    pub fn avg_score(&self) -> Option<MatchScore> {
        (self.scored_frames.as_u64() > 0)
            .then(|| MatchScore::new(self.match_score_total / self.scored_frames.as_u64() as f64))
    }
}
