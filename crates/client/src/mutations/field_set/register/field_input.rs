//! `FieldInput` - the cynic input object for one occupancy cell.

use cynic::InputObject;
use smearor_commons_geometry::Millimeters;
use tangible_objects_model::FieldName;

use super::shape_input::ShapeInput;

/// The `FieldInput` input object - a flat-named occupancy cell with
/// millimeter bounds plus an optional precise `shape` (when `null`
/// the flat rect is the hit-test geometry).
#[derive(InputObject)]
#[cynic(
    graphql_type = "FieldInput",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema",
    rename_all = "camelCase"
)]
pub(crate) struct FieldInput {
    /// Cell name.
    pub name: FieldName,
    /// Bounding box in mm (or 0..1 normalized under a window).
    pub x_min: Millimeters,
    /// Lower y bound.
    pub y_min: Millimeters,
    /// Upper x bound.
    pub x_max: Millimeters,
    /// Upper y bound.
    pub y_max: Millimeters,
    /// Precise hit-test geometry; `null` = the flat rect above.
    pub shape: Option<ShapeInput>,
}
