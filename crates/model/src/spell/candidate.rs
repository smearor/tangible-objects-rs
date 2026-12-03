//! `SpellCandidate` - a spell still "in the race" of a live gesture
//! episode.

use smearor_commons_geometry::Millimeters;

use super::SpellName;

/// Live-eligibility projection of a registered spell during an
/// in-progress gesture episode (SPELLS.md's debug view): the spell
/// is enabled, the episode's current facts satisfy its arming, and
/// the stroke count so far can still reach the spell's finger
/// count. Matching itself stays post-hoc - a candidate carries no
/// score yet.
#[derive(Debug, Clone, PartialEq)]
pub struct SpellCandidate {
    /// The spell this candidacy names.
    pub name: SpellName,
    /// The spell's configured corridor - the verdict boundary the
    /// eventual `score` is measured against.
    pub corridor: Millimeters,
}
