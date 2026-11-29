//! Wire input objects for the seat mutations - `AddSeatInput` and
//! `UpdateSeatInput` as cynic DTOs of the schema's input objects.
//!
//! `Seat`/`SeatPose` live in `smearor-commons-layout` and cannot
//! carry cynic derives, so the nested inputs are wire shapes
//! converted from the shared types (`TableAnchor` serializes through
//! its schema scalar).

use smearor_commons_geometry::Fraction;
use smearor_commons_geometry::RotationRad;
use smearor_commons_layout::Seat;
use smearor_commons_layout::SeatPose;
use smearor_commons_layout::TableAnchor;
use tangible_objects_model::PatternId;
use tangible_objects_model::SeatName;
use tangible_objects_model::SeatSessionName;

/// `SeatInput` wire shape - organizational seat inside `SeatPoseInput`.
#[derive(cynic::InputObject)]
#[cynic(
    graphql_type = "SeatInput",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema",
    rename_all = "camelCase"
)]
pub(crate) struct SeatInput {
    /// The table edge or corner the seat anchors to.
    anchor: TableAnchor,
    /// Position along the edge axis - `None` leaves distribution to
    /// the strategy.
    offset: Option<Fraction>,
}

impl From<Seat> for SeatInput {
    fn from(seat: Seat) -> Self {
        Self {
            anchor: seat.anchor,
            offset: seat.offset,
        }
    }
}

/// `SeatPoseInput` wire shape - `seat` plus free radial orientation.
#[derive(cynic::InputObject)]
#[cynic(
    graphql_type = "SeatPoseInput",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema",
    rename_all = "camelCase"
)]
pub(crate) struct SeatPoseInput {
    /// Organizational alignment.
    seat: SeatInput,
    /// Radial orientation in radians.
    orientation: RotationRad,
}

impl From<SeatPose> for SeatPoseInput {
    fn from(pose: SeatPose) -> Self {
        Self {
            seat: pose.seat.into(),
            orientation: pose.orientation,
        }
    }
}

/// `AddSeatInput` wire shape - session, name, optional marker and pose.
#[derive(cynic::InputObject)]
#[cynic(
    graphql_type = "AddSeatInput",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema",
    rename_all = "camelCase"
)]
pub(crate) struct AddSeatInput {
    /// Session receiving the seat.
    pub(crate) session: SeatSessionName,
    /// Seat name - unique within the session.
    pub(crate) name: SeatName,
    /// Marker profile anchoring the seat - `None` = virtual.
    pub(crate) marker: Option<PatternId>,
    /// Initial pose - placeholder for marker-backed, applied for
    /// virtual seats.
    pub(crate) pose: Option<SeatPoseInput>,
}

/// `UpdateSeatInput` wire shape - `None` fields keep their value.
#[derive(cynic::InputObject, Default)]
#[cynic(
    graphql_type = "UpdateSeatInput",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema",
    rename_all = "camelCase"
)]
pub(crate) struct UpdateSeatInput {
    /// New seat name.
    pub(crate) name: Option<SeatName>,
    /// Rebinds the marker profile.
    pub(crate) marker: Option<PatternId>,
    /// Clears the marker binding - the seat turns virtual.
    pub(crate) clear_marker: Option<bool>,
    /// New pose.
    pub(crate) pose: Option<SeatPoseInput>,
}
