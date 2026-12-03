//! `SpellRow` - one row of the spells card.

use smearor_commons_geometry::Millimeters;
use tangible_objects_model::FingerCount;
use tangible_objects_model::Owner;
use tangible_objects_model::SpellArming;
use tangible_objects_model::SpellName;

/// Display-relevant slice of a registered
/// [`tangible_objects_model::Spell`] plus its registration owner -
/// built per frame in `evdev_thread` from `engine.spells()` and
/// `engine.spell_owner()`.
#[derive(Debug, Clone)]
pub struct SpellRow {
    /// The spell's name.
    pub name: SpellName,
    /// Registering application; `None` for statically loaded spells.
    pub owner: Option<Owner>,
    /// Whether the spell participates in gesture matching
    /// (`SetSpellEnabled` command).
    pub enabled: bool,
    /// Simultaneous contacts the gesture uses.
    pub fingers: FingerCount,
    /// Per-finger template stroke count.
    pub strokes: usize,
    /// Max per-stroke deviation the matcher tolerates.
    pub corridor: Millimeters,
    /// Whether the gesture may be drawn larger/smaller than the
    /// template.
    pub scale_invariant: bool,
    /// How the gesture is initiated.
    pub arming: SpellArming,
}
