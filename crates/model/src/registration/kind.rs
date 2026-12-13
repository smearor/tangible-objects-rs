#[cfg(feature = "cynic")]
use crate::schema;
#[cfg(not(feature = "cynic"))]
use serde::Deserialize;
#[cfg(not(feature = "cynic"))]
use serde::Serialize;

/// Machine-readable category of a [`crate::RegistrationRejected`] result -
/// mirrors the `RegistrationError` variants so clients can switch on the
/// kind without parsing the `reason` string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(feature = "cynic"), derive(Serialize, Deserialize))]
#[cfg_attr(not(feature = "cynic"), serde(rename_all = "SCREAMING_SNAKE_CASE"))]
#[cfg_attr(feature = "async-graphql", derive(async_graphql::Enum))]
#[cfg_attr(feature = "cynic", derive(cynic::Enum))]
#[cfg_attr(
    feature = "cynic",
    cynic(
        schema_path = "../graphql/schema.graphql",
        rename_all = "SCREAMING_SNAKE_CASE"
    )
)]
// Under `cynic` the derive owns serde - same wire values either way.
pub enum RejectionKind {
    /// The referenced pattern ID is not registered.
    PatternNotFound,
    /// The profile fingerprint collides with a registered profile.
    FingerprintCollision,
    /// The field set contains overlapping fields - `overlap` carries
    /// the structured detail.
    FieldsOverlap,
    /// A field's shape is unusable (degenerate/self-intersecting or
    /// non-rectangular under a normalized anchor).
    InvalidFieldShape,
    /// A field set with this name is already registered.
    DuplicateFieldSet,
    /// A dead zone with this name is already registered.
    DuplicateDeadZone,
    /// The spell's exclusive zone overlaps a field (SPELLS.md's
    /// zone/field exclusion).
    SpellZoneOverlapsField,
    /// The profile already has a different owner.
    ProfileAlreadyOwned,
    /// The profile is not owned by the releasing application.
    ProfileNotOwnedBy,
    /// The referenced seat session is not claimed.
    SessionNotFound,
    /// The seat session already has a different owner.
    SessionAlreadyOwned,
    /// The seat session is not owned by the calling application.
    SessionNotOwnedBy,
    /// The referenced seat ID is not registered.
    SeatNotFound,
    /// A seat with this name already exists in the session.
    DuplicateSeat,
    /// The seat's marker profile is not registered.
    MarkerProfileNotFound,
}
