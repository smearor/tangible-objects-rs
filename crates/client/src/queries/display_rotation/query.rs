//! `DisplayRotationQuery` - the cynic fragment for the
//! `displayRotation` query.

use cynic::QueryFragment;
use tangible_objects_model::DisplayRotation;

/// Root-field wrapper for the `displayRotation` query - cynic
/// derives the document and checks the field against
/// `schema.graphql` at compile time.
#[allow(dead_code)]
#[derive(QueryFragment)]
#[cynic(
    graphql_type = "QueryRoot",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema"
)]
pub(crate) struct DisplayRotationQuery {
    /// `displayRotation` field.
    display_rotation: DisplayRotation,
}
