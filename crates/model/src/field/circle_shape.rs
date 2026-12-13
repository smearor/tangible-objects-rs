#[cfg(feature = "cynic")]
use crate::schema;
use serde::Deserialize;
use serde::Serialize;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Vec2;

/// A circular [`crate::Shape`]: center point and radius in the set's
/// coordinate space (millimeters).
///
/// Rotationally invariant - a circle field survives card rotation
/// without re-registration, which makes it the natural shape for round
/// UI cards (drum pads, dials).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "async-graphql", derive(async_graphql::SimpleObject))]
pub struct CircleShape {
    /// Center point in millimeters.
    pub center: Vec2<Millimeters>,
    /// Radius in millimeters; must be positive.
    pub radius: Millimeters,
}

/// The derive cannot map `center` onto `Vec2` - the schema's `Point`
/// object needs an explicit child selection.
#[cfg(feature = "cynic")]
impl cynic::QueryFragment for CircleShape {
    type SchemaType = schema::CircleShape;
    type VariablesFields = ();
    const TYPE: Option<&'static str> = Some("CircleShape");

    /// Selects `radius` and descends into `center`'s `x`/`y` through
    /// the `PointFragment` helper.
    fn query(
        builder: cynic::queries::SelectionBuilder<'_, Self::SchemaType, Self::VariablesFields>,
    ) {
        let mut builder = builder;
        let mut center =
            builder.select_field::<schema::__fields::CircleShape::center, schema::Point>();
        <crate::cynic_schema::PointFragment as cynic::QueryFragment>::query(
            center.select_children(),
        );
        let _ =
            builder.select_field::<schema::__fields::CircleShape::radius, schema::Millimeters>();
    }
}

impl CircleShape {
    /// Whether the shape is usable as a hit-test region: positive
    /// radius and finite center.
    pub fn is_valid(&self) -> bool {
        self.radius.as_f64() > 0.0 && self.center.x.is_finite() && self.center.y.is_finite()
    }
}

#[cfg(test)]
mod tests {
    use super::CircleShape;
    use smearor_commons_geometry::Millimeters;
    use smearor_commons_geometry::Vec2;

    #[test]
    fn validity_requires_positive_radius() {
        let center = Vec2::new(10.0, 10.0);
        assert!(
            CircleShape {
                center,
                radius: Millimeters::new(5.0)
            }
            .is_valid()
        );
        assert!(
            !CircleShape {
                center,
                radius: Millimeters::new(0.0)
            }
            .is_valid()
        );
        assert!(
            !CircleShape {
                center,
                radius: Millimeters::new(-1.0)
            }
            .is_valid()
        );
        assert!(
            !CircleShape {
                center: Vec2::new(f64::NAN, 0.0),
                radius: Millimeters::new(5.0)
            }
            .is_valid()
        );
    }
}
