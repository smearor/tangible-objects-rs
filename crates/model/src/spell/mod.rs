//! `spell` - multi-finger gesture recognition (SPELLS.md):
//! per-finger template polylines matched via discrete-Fréchet
//! corridor after translation/scale normalization.

mod arming;
mod candidate;
mod constellation;
mod definition;
mod diagnostics;
mod finger_count;
mod matched;
mod name;
mod stroke_polyline;
mod stroke_score;

pub use arming::SpellArming;
pub use candidate::SpellCandidate;
pub use constellation::HAND_SPAN_MM;
pub use constellation::hand_clusters;
pub use constellation::plausible_hands;
pub use definition::REFERENCE_EXTENT_MM;
pub use definition::Spell;
pub use diagnostics::SpellDiagnostics;
pub use finger_count::FingerCount;
pub use matched::SpellMatched;
pub use name::SpellName;
pub use stroke_polyline::RETRACE_RADIUS_MM;
pub use stroke_polyline::STROKE_SAMPLES;
pub use stroke_polyline::StrokePolyline;
pub use stroke_score::StrokeScore;
