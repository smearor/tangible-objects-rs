//! `PointInput` - the cynic input object for a 2D point in
//! millimeters, the input counterpart of `Point`.

use cynic::InputObject;
use smearor_commons_geometry::Millimeters;

/// The `PointInput` input object - a point in millimeters.
#[derive(InputObject)]
#[cynic(
    graphql_type = "PointInput",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema",
    rename_all = "camelCase"
)]
pub(crate) struct PointInput {
    /// X coordinate.
    pub x: Millimeters,
    /// Y coordinate.
    pub y: Millimeters,
}
