use std::ops::Deref;

use super::PinPositions;
use super::SlotSet;
use super::TouchPoint;
use crate::CandidateIndices;
use crate::CombinationBuf;
use crate::PointBuf;
use crate::TakenIndices;

/// The active contacts of one frame - a borrowed view, not an
/// allocation.
///
/// `Deref` keeps `len`/`iter`/indexing free; matching, tracking and
/// field APIs take `TouchSet` so "the frame's contacts" is a named
/// concept, not an anonymous slice.
#[derive(Debug, Clone, Copy)]
pub struct TouchSet<'a>(pub &'a [TouchPoint]);

impl<'a> TouchSet<'a> {
    /// The empty contact set.
    pub const EMPTY: Self = Self(&[]);

    /// Wraps a contact slice.
    pub const fn new(touches: &'a [TouchPoint]) -> Self {
        Self(touches)
    }

    /// The wrapped slice.
    pub const fn as_slice(self) -> &'a [TouchPoint] {
        self.0
    }
}

impl Default for TouchSet<'_> {
    /// The empty contact set - same as [`TouchSet::EMPTY`].
    fn default() -> Self {
        Self::EMPTY
    }
}

impl TouchSet<'_> {
    /// Collects the positions of the `indices`-selected contacts - the
    /// measured point set a candidate combination refers to.
    pub fn positions_of(self, indices: &[usize]) -> PointBuf {
        PointBuf(indices.iter().map(|&i| self.0[i].pos).collect())
    }

    /// Touch indices of the contacts whose slot is in `slots` - the
    /// reverse lookup of [`Self::positions_of`]: bound slots → the
    /// combination a re-match tries (TRACKING_STABILIZATION.md).
    pub fn indices_of_slots(&self, slots: &SlotSet) -> CombinationBuf {
        self.0
            .iter()
            .enumerate()
            .filter(|(_, touch)| slots.contains(&touch.slot))
            .map(|(index, _)| index)
            .collect()
    }

    /// Positions of the contacts whose slot is in `slots` - the live
    /// pin geometry of a tracked figure: bound slots resolved to
    /// their current contact positions, in touch order.
    pub fn positions_of_slots(&self, slots: &SlotSet) -> PinPositions {
        self.0
            .iter()
            .filter(|touch| slots.contains(&touch.slot))
            .map(|touch| touch.pos)
            .collect()
    }

    /// Indices of touch points not in `excluded` - the free candidate
    /// positions of a matching pass (TRACKING_STABILIZATION.md):
    /// the caller unions incumbent-reserved and already-matched
    /// indices into one taken set.
    pub fn available_indices(&self, excluded: &TakenIndices) -> CandidateIndices {
        (0..self.len())
            .filter(|index| !excluded.contains(index))
            .collect()
    }

    /// Slots of the contacts satisfying `predicate` - positional stages
    /// express their mask as one filter and let the view do the walk.
    pub fn slots_where(self, mut predicate: impl FnMut(&TouchPoint) -> bool) -> SlotSet {
        self.0
            .iter()
            .filter(|touch| predicate(touch))
            .map(|touch| touch.slot)
            .collect()
    }
}

impl<'a> IntoIterator for TouchSet<'a> {
    type Item = &'a TouchPoint;
    type IntoIter = std::slice::Iter<'a, TouchPoint>;

    /// Iterating a set is iterating its slice.
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a> From<&'a [TouchPoint]> for TouchSet<'a> {
    fn from(touches: &'a [TouchPoint]) -> Self {
        Self(touches)
    }
}

impl<'a, const N: usize> From<&'a [TouchPoint; N]> for TouchSet<'a> {
    fn from(touches: &'a [TouchPoint; N]) -> Self {
        Self(touches)
    }
}

impl<'a> From<&'a Vec<TouchPoint>> for TouchSet<'a> {
    fn from(touches: &'a Vec<TouchPoint>) -> Self {
        Self(touches)
    }
}

impl<'a> Deref for TouchSet<'a> {
    type Target = [TouchPoint];

    /// Touch sets view contacts transparently.
    fn deref(&self) -> &[TouchPoint] {
        self.0
    }
}
