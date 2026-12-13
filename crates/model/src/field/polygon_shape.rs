#[cfg(feature = "cynic")]
use crate::schema;
use serde::Deserialize;
use serde::Serialize;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Polygon;
use smearor_commons_geometry::Vec2;

/// A polygonal [`crate::Shape`]: a vertex ring in the set's coordinate
/// space (millimeters).
///
/// Concave rings are allowed - the only consumer is the point-in-ring
/// hit test, which handles concavity natively. Validity is checked at
/// registration: at least three vertices, no consecutive duplicates,
/// no self-intersection, non-degenerate area (FIELD_SET_PASSTHROUGH.md).
/// Points serialize as compact `[x, y]` pairs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "async-graphql", derive(async_graphql::SimpleObject))]
pub struct PolygonShape {
    /// Vertex ring in millimeters (implicitly closed - the last
    /// vertex connects back to the first). Compact `[[x, y], ...]`
    /// pairs for TOML/D-Bus payloads; under `cynic` the GraphQL
    /// `Point { x, y }` objects are decoded via the canonical
    /// `Vec2` map form instead.
    #[cfg_attr(
        not(feature = "cynic"),
        serde(with = "smearor_commons_geometry::serde_points")
    )]
    pub points: Vec<Vec2<Millimeters>>,
}

/// The derive cannot map `points` onto `Vec<Vec2>` - the schema's
/// `Point` objects need an explicit child selection.
#[cfg(feature = "cynic")]
impl cynic::QueryFragment for PolygonShape {
    type SchemaType = schema::PolygonShape;
    type VariablesFields = ();
    const TYPE: Option<&'static str> = Some("PolygonShape");

    /// Selects `points` and descends into each `Point`'s `x`/`y` -
    /// `Vec<PointFragment>::query` unwraps the list selection.
    fn query(
        builder: cynic::queries::SelectionBuilder<'_, Self::SchemaType, Self::VariablesFields>,
    ) {
        let mut builder = builder;
        let mut points =
            builder.select_field::<schema::__fields::PolygonShape::points, Vec<schema::Point>>();
        <Vec<crate::cynic_schema::PointFragment> as cynic::QueryFragment>::query(
            points.select_children(),
        );
    }
}

impl PolygonShape {
    /// The technical polygon view used for the geometric queries.
    pub fn polygon(&self) -> Polygon<Millimeters> {
        Polygon::new(self.points.clone())
    }

    /// Whether the ring is usable as a hit-test region: at least
    /// three finite vertices, no consecutive duplicates, simple (no
    /// self-intersection) and non-degenerate area.
    pub fn is_valid(&self) -> bool {
        if self.points.len() < 3 {
            return false;
        }
        if self
            .points
            .iter()
            .any(|point| !point.x.is_finite() || !point.y.is_finite())
        {
            return false;
        }
        if self
            .points
            .iter()
            .zip(self.points.iter().skip(1))
            .any(|(a, b)| a == b)
        {
            return false;
        }
        let polygon = self.polygon();
        polygon.is_simple() && polygon.signed_area().abs().as_f64() > 1e-9
    }
}

#[cfg(test)]
mod tests {
    use super::PolygonShape;
    use smearor_commons_geometry::Vec2;

    fn ring(points: &[(f64, f64)]) -> PolygonShape {
        PolygonShape {
            points: points
                .iter()
                .map(|point| Vec2::new(point.0, point.1))
                .collect(),
        }
    }

    #[test]
    fn valid_ring_passes() {
        assert!(ring(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]).is_valid());
        // Concave is allowed.
        assert!(
            ring(&[
                (0.0, 0.0),
                (10.0, 0.0),
                (10.0, 10.0),
                (5.0, 3.0),
                (0.0, 10.0)
            ])
            .is_valid()
        );
    }

    #[test]
    fn rejects_degenerate_and_broken_rings() {
        // Too few points.
        assert!(!ring(&[(0.0, 0.0), (10.0, 0.0)]).is_valid());
        // Consecutive duplicates.
        assert!(!ring(&[(0.0, 0.0), (0.0, 0.0), (10.0, 10.0)]).is_valid());
        // Collinear - zero area.
        assert!(!ring(&[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0)]).is_valid());
        // Bowtie - self-intersecting.
        assert!(!ring(&[(0.0, 0.0), (10.0, 10.0), (10.0, 0.0), (0.0, 10.0)]).is_valid());
        // Non-finite coordinate.
        assert!(!ring(&[(0.0, 0.0), (f64::NAN, 0.0), (10.0, 10.0)]).is_valid());
    }
}
