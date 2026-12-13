//! `FieldSetRow` - one row of the field-sets card.

use tangible_objects_model::FieldPolicy;
use tangible_objects_model::FieldSetName;
use tangible_objects_model::Owner;
use tangible_objects_model::WindowAnchor;

/// Display-relevant slice of a registered
/// [`tangible_objects_model::FieldSet`] plus its registration owner
/// and live occupancy - built per frame in `evdev_thread` from
/// `engine.field_sets()`, `engine.field_set_owner()` and
/// `engine.field_set_occupied_count()`.
#[derive(Debug, Clone)]
pub struct FieldSetRow {
    /// The set's name.
    pub name: FieldSetName,
    /// Registering application; `None` for statically loaded sets.
    pub owner: Option<Owner>,
    /// Window anchor the field coordinates resolve against; `None`
    /// for screen-absolute sets.
    pub window: Option<WindowAnchor>,
    /// Contact policy of the set - has precedence over `suppress`
    /// (`passthrough` wins, registration already normalized a
    /// conflicting flag).
    pub policy: FieldPolicy,
    /// Whether contacts inside the set's fields are withheld from
    /// the OS under the `suppress` policy.
    pub suppress: bool,
    /// Whether the set currently tracks occupancy
    /// (`SetFieldSetEnabled` command).
    pub enabled: bool,
    /// Number of occupancy fields in the set.
    pub field_count: usize,
    /// Fields currently holding a confirmed (debounced) contact.
    pub occupied_count: usize,
    /// Fields holding a raw contact right now - undebounced, the
    /// meter reads this so short taps stay visible.
    pub pending_count: usize,
}
