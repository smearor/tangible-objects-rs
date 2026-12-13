//! `RegisterFieldSetInput` - the cynic input object for
//! `registerFieldSet`, a wire DTO of [`FieldSet`].

use cynic::InputObject;
use smearor_commons_geometry::Millimeters;
use tangible_objects_model::FieldPolicy;
use tangible_objects_model::FieldSet;
use tangible_objects_model::FieldSetName;
use tangible_objects_model::FrameCount;
use tangible_objects_model::Shape;

use crate::mutations::field_set::register::field_input::FieldInput;
use crate::mutations::field_set::register::point_input::PointInput;
use crate::mutations::field_set::register::shape_input::CircleInput;
use crate::mutations::field_set::register::shape_input::PolygonInput;
use crate::mutations::field_set::register::shape_input::ShapeInput;
use crate::mutations::field_set::register::window_input::WindowInput;

/// The `RegisterFieldSetInput` input object - wire DTO of
/// [`FieldSet`].
#[derive(InputObject)]
#[cynic(
    graphql_type = "RegisterFieldSetInput",
    schema_path = "../graphql/schema.graphql",
    schema_module = "tangible_objects_model::schema",
    rename_all = "camelCase"
)]
pub(crate) struct RegisterFieldSetInput {
    /// Set name (namespace for its fields).
    name: FieldSetName,
    /// Debounce stability in frames.
    stability: Option<FrameCount>,
    /// Optional window anchor.
    window: Option<WindowInput>,
    /// Whether contacts inside these fields are suppressed.
    suppress: Option<bool>,
    /// Contact policy (`suppress`/`PASSTHROUGH`).
    policy: Option<FieldPolicy>,
    /// The cells.
    fields: Vec<FieldInput>,
}

impl From<&FieldSet> for RegisterFieldSetInput {
    /// Projects the field set into the wire input shape. Rect fields
    /// travel as the flat bounds alone; circles/polygons carry the
    /// bounding box flat plus the precise `shape`
    /// (FIELD_SET_PASSTHROUGH.md).
    fn from(set: &FieldSet) -> Self {
        Self {
            name: set.name.clone(),
            stability: Some(set.stability),
            window: set.window.as_ref().map(|w| WindowInput {
                x_offset: w.x_offset,
                y_offset: w.y_offset,
                width: w.width,
                height: w.height,
            }),
            suppress: Some(set.suppress),
            policy: Some(set.policy),
            fields: set
                .fields
                .iter()
                .map(|f| {
                    let bounding = f.shape.bounding_region();
                    let shape = match &f.shape {
                        Shape::Rect(_) => None,
                        Shape::Circle(c) => Some(ShapeInput::Circle(CircleInput {
                            center: PointInput {
                                x: Millimeters(c.center.x),
                                y: Millimeters(c.center.y),
                            },
                            radius: c.radius,
                        })),
                        Shape::Polygon(p) => Some(ShapeInput::Polygon(PolygonInput {
                            points: p
                                .points
                                .iter()
                                .map(|pt| PointInput {
                                    x: Millimeters(pt.x),
                                    y: Millimeters(pt.y),
                                })
                                .collect(),
                        })),
                    };
                    FieldInput {
                        name: f.name.clone(),
                        x_min: bounding.x_min,
                        y_min: bounding.y_min,
                        x_max: bounding.x_max,
                        y_max: bounding.y_max,
                        shape,
                    }
                })
                .collect(),
        }
    }
}
