use crate::DeadZoneName;
use crate::FieldName;
use crate::FieldSetName;
use crate::Owner;
use crate::PatternId;
use crate::PatternName;
use crate::Region;
use crate::SeatId;
use crate::SeatName;
use crate::SeatSessionName;
use crate::SpellName;
use thiserror::Error;

/// Errors produced by runtime profile and field-set registration
/// (DYNAMIC_PROFILES.md).
///
/// Lives in `model` so the control-command reply channel can carry the
/// typed rejection to interface crates (GraphQL/D-Bus/MCP) instead of a
/// pre-formatted string.
#[derive(Debug, Error)]
pub enum RegistrationError {
    /// The referenced pattern ID is not registered.
    #[error("pattern {0} not found")]
    PatternNotFound(PatternId),
    /// The profile's geometric fingerprint collides with an already
    /// registered pattern - registration is rejected so the new
    /// profile cannot shadow the incumbent.
    #[error("fingerprint collides with registered profile '{0}'")]
    FingerprintCollision(PatternName),
    /// The field set contains overlapping fields - an occupancy field
    /// must not suppress the same slot twice. Carries the offending pair
    /// and the intersection region so the rejection explains itself in
    /// logs and responses.
    #[error("field set '{0}' has overlapping fields: '{1}' overlaps '{2}' (overlap: {3})")]
    FieldsOverlap(FieldSetName, FieldName, FieldName, Region),
    /// A field's shape is unusable: a non-positive circle radius, a
    /// degenerate or self-intersecting polygon, or a non-rectangular
    /// shape under a normalized window anchor (FIELD_SET_PASSTHROUGH.md).
    #[error("field set '{0}' has an invalid field: '{1}'")]
    InvalidFieldShape(FieldSetName, FieldName),
    /// A field set with this name is already registered.
    #[error("field set '{0}' already registered")]
    DuplicateFieldSet(FieldSetName),
    /// A dead zone with this name is already registered.
    #[error("dead zone '{0}' already registered")]
    DuplicateDeadZone(DeadZoneName),
    /// The spell's exclusive zone overlaps a field - the zone
    /// reserves its area for gestures while the field expects
    /// occupancy (SPELLS.md). Carries the spell and the offending
    /// field so the rejection explains itself in logs and
    /// responses.
    #[error("spell '{0}' exclusive zone overlaps field '{1}'")]
    SpellZoneOverlapsField(SpellName, FieldName),
    /// The profile already has a different owner - only owner-less
    /// profiles are claimable (`claimProfile`). Carries the profile
    /// name for logging; the claim itself addresses the profile by ID.
    #[error("profile '{0}' is already owned by '{1}'")]
    ProfileAlreadyOwned(PatternName, Owner),
    /// The profile is not owned by the releasing application - either
    /// owner-less or claimed by a different owner (`releaseProfile`).
    #[error("profile '{0}' is not owned by '{1}'")]
    ProfileNotOwnedBy(PatternName, Owner),
    /// The referenced seat session is not claimed
    /// (`claimSeatSession` first, TANGIBLE_OBJECTS_TABLE_TOP_SEAT.md).
    #[error("seat session '{0}' not found")]
    SessionNotFound(SeatSessionName),
    /// The seat session already has a different owner - only
    /// owner-less sessions are claimable (`claimSeatSession`).
    #[error("seat session '{0}' is already owned by '{1}'")]
    SessionAlreadyOwned(SeatSessionName, Owner),
    /// The seat session (or one of its seats) is not owned by the
    /// calling application - only the owner may release the session
    /// or mutate its roster.
    #[error("seat session '{0}' is not owned by '{1}'")]
    SessionNotOwnedBy(SeatSessionName, Owner),
    /// The referenced seat ID is not registered in any session.
    #[error("seat {0} not found")]
    SeatNotFound(SeatId),
    /// A seat with this name already exists in the session.
    #[error("seat '{0}' already exists in the session")]
    DuplicateSeat(SeatName),
    /// The marker profile a seat should anchor to is not registered.
    #[error("marker profile {0} not found")]
    MarkerProfileNotFound(PatternId),
}
