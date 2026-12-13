//! `RegionInput` - the cynic input object for a bounding box,
//! shared with the `ShapeInput` `rect` member.

use cynic::InputObject;
use smearor_commons_geometry::Millimeters;

/// The `RegionInput` input object - a bounding box in millimeters.
#[derive(InputObject)]
#[cynic(
    graphql_type = "RegionInput",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema",
    rename_all = "camelCase"
)]
pub(crate) struct RegionInput {
    /// Lower x bound.
    pub x_min: Millimeters,
    /// Lower y bound.
    pub y_min: Millimeters,
    /// Upper x bound.
    pub x_max: Millimeters,
    /// Upper y bound.
    pub y_max: Millimeters,
}
