#[cfg(feature = "cynic")]
use crate::schema;
#[cfg(not(feature = "cynic"))]
use serde::Deserialize;
use serde::Serialize;

use crate::FieldName;
use crate::Shape;

/// A single occupancy cell of a [`crate::FieldSet`]: a named shape whose
/// touch contacts count as occupation.
///
/// The shape is serialized flattened - a TOML `[[fields]]` entry
/// carries `name` plus the shape keys directly (`x_min`/... for
/// rectangles, `center`/`radius` for circles, `points` for polygons;
/// see [`crate::Shape`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(not(feature = "cynic"), derive(Deserialize))]
#[cfg_attr(feature = "async-graphql", derive(async_graphql::SimpleObject))]
#[cfg_attr(feature = "async-graphql", graphql(complex))]
#[cfg_attr(feature = "cynic", derive(cynic::QueryFragment))]
#[cfg_attr(
    feature = "cynic",
    cynic(
        schema_path = "../graphql/schema.graphql",
        graphql_type = "Field",
        no_deserialize,
        rename_all = "camelCase"
    )
)]
pub struct Field {
    /// Cell name (e.g. `"a1"` on a chess board).
    pub name: FieldName,
    /// Hit-test geometry in the set's coordinate space (screen mm, or
    /// window-relative / normalized when the set has an anchor;
    /// non-rectangular shapes always use millimeters). Serialized
    /// flattened - a TOML `[[fields]]` entry carries `name` plus the
    /// shape keys directly.
    #[serde(flatten)]
    pub shape: Shape,
}

/// Under `cynic` the GraphQL response nests the shape under its own
/// `shape` key while TOML/D-Bus still flatten it - both forms decode.
#[cfg(feature = "cynic")]
impl<'de> serde::Deserialize<'de> for Field {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Wire {
            /// GraphQL response: `{name, shape: {...}}`.
            Nested { name: FieldName, shape: Shape },
            /// TOML/D-Bus: `{name, x_min, ...}` - the bounds are flat.
            Flat {
                name: FieldName,
                #[serde(flatten)]
                shape: Shape,
            },
        }
        Ok(
            match <Wire as serde::Deserialize>::deserialize(deserializer)? {
                Wire::Nested { name, shape } | Wire::Flat { name, shape } => Self { name, shape },
            },
        )
    }
}

/// The historic `region` field stays on the GraphQL surface: it reports
/// the shape's bounding box so existing clients keep resolving it.
#[cfg(feature = "async-graphql")]
#[async_graphql::ComplexObject]
impl Field {
    /// Bounding box of the shape in the set's coordinate space -
    /// kept for backwards compatibility, superseded by `shape`.
    async fn region(&self) -> crate::Region {
        self.shape.bounding_region()
    }
}
