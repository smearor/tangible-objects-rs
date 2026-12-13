//! `FieldCellStats` - one field's live counters for the GUI overlay.

use std::time::Instant;

use tangible_objects_model::ContactCount;
use tangible_objects_model::FieldName;
use tangible_objects_model::FieldSetName;

/// Per-field activity snapshot: the instantaneous (undebounced)
/// contact count, the cumulative handled-contact totals split by
/// what the set did with them, and when the field was last live.
#[derive(Debug, Clone)]
pub struct FieldCellStats {
    /// The field set the cell belongs to.
    pub set: FieldSetName,
    /// The field inside the set.
    pub field: FieldName,
    /// Raw contacts inside right now - no debounce, feeds the
    /// overlay's live counter and the card's occupancy meter so
    /// short taps stay visible.
    pub pending: ContactCount,
    /// Contacts that entered while the set let them through
    /// (passthrough or plain enabled without `suppress`).
    pub forwarded_total: ContactCount,
    /// Contacts that entered while the set suppressed them.
    pub suppressed_total: ContactCount,
    /// When the field last held a raw contact - `None` when it
    /// never did since registration.
    pub last_occupied: Option<Instant>,
}
