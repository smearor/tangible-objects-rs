//! `ShapeInput` - oneof wire DTO of [`Shape`]: exactly one of a
//! `rect`/`circle`/`polygon` member (FIELD_SET_PASSTHROUGH.md).

use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Vec2;
use tangible_objects_model::CircleShape;
use tangible_objects_model::PolygonShape;
use tangible_objects_model::Region;
use tangible_objects_model::Shape;

use super::point_input::PointInput;
use super::region_input::RegionInput;

/// A field's hit-test geometry - exactly one member.
#[derive(async_graphql::OneofObject)]
pub(crate) enum ShapeInput {
    /// Axis-aligned bounding box (the classic field shape).
    Rect(RegionInput),
    /// Circle (center + radius in millimeters).
    Circle(CircleInput),
    /// Polygon (implicitly closed vertex ring in millimeters).
    Polygon(PolygonInput),
}

/// Circle geometry input.
#[derive(async_graphql::InputObject)]
pub(crate) struct CircleInput {
    /// Center point.
    center: PointInput,
    /// Radius in millimeters.
    radius: Millimeters,
}

/// Polygon geometry input.
#[derive(async_graphql::InputObject)]
pub(crate) struct PolygonInput {
    /// Vertex ring; the last vertex connects back to the first.
    points: Vec<PointInput>,
}

impl From<&ShapeInput> for Shape {
    /// Projects the wire shape into the domain shape.
    fn from(input: &ShapeInput) -> Self {
        match input {
            ShapeInput::Rect(rect) => Self::Rect(Region::from(rect)),
            ShapeInput::Circle(circle) => Self::Circle(CircleShape {
                center: Vec2::from(&circle.center),
                radius: circle.radius,
            }),
            ShapeInput::Polygon(polygon) => Self::Polygon(PolygonShape {
                points: polygon.points.iter().map(Vec2::from).collect(),
            }),
        }
    }
}

#[cfg(test)]
impl CircleInput {
    /// Test-only constructor for sibling input modules' tests.
    pub(crate) fn test_circle(center: PointInput, radius: f64) -> Self {
        Self {
            center,
            radius: Millimeters(radius),
        }
    }
}

#[cfg(test)]
impl PolygonInput {
    /// Test-only constructor for sibling input modules' tests.
    pub(crate) fn test_polygon(points: Vec<PointInput>) -> Self {
        Self { points }
    }
}

#[cfg(test)]
mod tests {
    use super::CircleInput;
    use super::PolygonInput;
    use super::ShapeInput;
    use crate::schema::input::point_input::PointInput;
    use crate::schema::input::region_input::RegionInput;
    use smearor_commons_geometry::Millimeters;
    use tangible_objects_model::Shape;

    fn point(x: f64, y: f64) -> PointInput {
        PointInput::test_point(x, y)
    }

    #[test]
    fn projects_all_members() {
        let rect: Shape = Shape::from(&ShapeInput::Rect(RegionInput::test_rect(
            1.0, 2.0, 3.0, 4.0,
        )));
        assert!(matches!(rect, Shape::Rect(_)));

        let circle: Shape = Shape::from(&ShapeInput::Circle(CircleInput {
            center: point(10.0, 20.0),
            radius: Millimeters(30.0),
        }));
        assert!(matches!(circle, Shape::Circle(_)));

        let polygon: Shape = Shape::from(&ShapeInput::Polygon(PolygonInput::test_polygon(vec![
            point(0.0, 0.0),
            point(10.0, 0.0),
            point(10.0, 10.0),
        ])));
        assert!(matches!(polygon, Shape::Polygon(_)));
    }
}
