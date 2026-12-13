//! `CellState` - the debounce state of one occupancy field.

use std::collections::BTreeSet;
use std::time::Instant;

use tangible_objects_model::ContactCount;
use tangible_objects_model::FrameCount;
use tangible_objects_model::TouchPointSlot;

/// Per-field debounce state plus the cumulative activity counters
/// and the live-contact timestamp the GUI overlay reads.
#[derive(Clone, Default)]
pub(crate) struct CellState {
    /// The last confirmed (emitted) contact count.
    pub stable_count: ContactCount,
    /// The candidate count currently being confirmed.
    pub pending_count: ContactCount,
    /// Consecutive frames at `pending_count`.
    pub run_length: FrameCount,
    /// Slots inside the field on the last update - the enter-edge
    /// of this set feeds the cumulative action counters.
    pub inside_slots: BTreeSet<TouchPointSlot>,
    /// Contacts that entered while the set let them through
    /// (passthrough or plain enabled, no `suppress`).
    pub forwarded_total: ContactCount,
    /// Contacts that entered while the set suppressed them.
    pub suppressed_total: ContactCount,
    /// When the field last held a raw contact - the overlay's
    /// afterglow decays from this timestamp.
    pub last_occupied: Option<Instant>,
}
