//! `FieldInput` - one occupancy cell of a field set, a wire DTO of
//! [`Field`].

use smearor_commons_geometry::Millimeters;
use tangible_objects_model::Field;
use tangible_objects_model::FieldName;
use tangible_objects_model::Region;
use tangible_objects_model::Shape;

use super::shape_input::ShapeInput;

/// One occupancy cell. `shape` (when given) wins over the flat
/// rectangle bounds, which stay required so existing clients are
/// unaffected; non-rectangular registrants carry the bounding box
/// flat plus the precise shape (FIELD_SET_PASSTHROUGH.md).
#[derive(async_graphql::InputObject)]
pub(crate) struct FieldInput {
    /// Cell name.
    name: FieldName,
    /// Bounding box in mm (or 0..1 normalized when the window carries
    /// width/height).
    x_min: Millimeters,
    /// Lower y bound.
    y_min: Millimeters,
    /// Upper x bound.
    x_max: Millimeters,
    /// Upper y bound.
    y_max: Millimeters,
    /// Precise hit-test geometry; `null` = the flat rect above.
    shape: Option<ShapeInput>,
}

impl From<&FieldInput> for Field {
    /// Projects the wire cell into the domain field.
    fn from(f: &FieldInput) -> Self {
        let shape = match &f.shape {
            Some(shape) => Shape::from(shape),
            None => Region {
                x_min: f.x_min,
                y_min: f.y_min,
                x_max: f.x_max,
                y_max: f.y_max,
            }
            .into(),
        };
        Self {
            name: f.name.clone(),
            shape,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FieldInput;
    use crate::schema::input::point_input::PointInput;
    use crate::schema::input::shape_input::CircleInput;
    use crate::schema::input::shape_input::ShapeInput;
    use smearor_commons_geometry::Millimeters;
    use tangible_objects_model::Field;
    use tangible_objects_model::FieldName;
    use tangible_objects_model::Shape;

    fn input(shape: Option<ShapeInput>) -> FieldInput {
        FieldInput {
            name: FieldName::from("cell"),
            x_min: Millimeters(0.0),
            y_min: Millimeters(0.0),
            x_max: Millimeters(100.0),
            y_max: Millimeters(80.0),
            shape,
        }
    }

    #[test]
    fn rect_fallback_without_shape() {
        let field = Field::from(&input(None));
        assert!(matches!(field.shape, Shape::Rect(_)));
    }

    #[test]
    fn shape_wins_over_flat_bounds() {
        let field = Field::from(&input(Some(ShapeInput::Circle(CircleInput::test_circle(
            PointInput::test_point(50.0, 40.0),
            20.0,
        )))));
        assert!(matches!(field.shape, Shape::Circle(_)));
    }
}
