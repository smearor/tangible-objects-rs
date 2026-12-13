//! `ShapeInput` - the cynic oneof input object for a field's
//! hit-test geometry (FIELD_SET_PASSTHROUGH.md).

use cynic::InputObject;
use smearor_commons_geometry::Millimeters;

use super::point_input::PointInput;
use super::region_input::RegionInput;

/// The `ShapeInput` oneof input object - exactly one member.
#[derive(InputObject)]
#[cynic(
    graphql_type = "ShapeInput",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema",
    rename_all = "camelCase"
)]
pub(crate) enum ShapeInput {
    /// Axis-aligned bounding box - present for schema completeness;
    /// rect fields travel as the flat bounds without a `shape` member.
    #[allow(dead_code)]
    Rect(RegionInput),
    /// Circle (center + radius).
    Circle(CircleInput),
    /// Polygon (implicitly closed vertex ring).
    Polygon(PolygonInput),
}

/// The `CircleInput` input object.
#[derive(InputObject)]
#[cynic(
    graphql_type = "CircleInput",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema",
    rename_all = "camelCase"
)]
pub(crate) struct CircleInput {
    /// Center point.
    pub center: PointInput,
    /// Radius in millimeters.
    pub radius: Millimeters,
}

/// The `PolygonInput` input object.
#[derive(InputObject)]
#[cynic(
    graphql_type = "PolygonInput",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema",
    rename_all = "camelCase"
)]
pub(crate) struct PolygonInput {
    /// Vertex ring; the last vertex connects back to the first.
    pub points: Vec<PointInput>,
}
