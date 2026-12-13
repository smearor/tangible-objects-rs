#[cfg(feature = "cynic")]
use crate::schema;
use serde::Deserialize;
use serde::Serialize;
use smearor_commons_geometry::Circle;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Vec2;

use super::CircleShape;
use super::PolygonShape;
use crate::Region;

/// Hit-test geometry of a [`crate::Field`]: the shape a contact is
/// tested against inside the set's coordinate space.
///
/// Serialized `untagged` and flattened into the field entry, so the
/// historic flat bounds (`x_min`/`y_min`/`x_max`/`y_max`) keep reading
/// as [`Self::Rect`] - existing `fields.d` files stay valid without
/// migration:
///
/// ```toml
/// [[fields]]
/// name = "a1"                # rectangle (legacy format)
/// x_min = 0.0
/// y_min = 0.0
/// x_max = 100.0
/// y_max = 100.0
///
/// [[fields]]
/// name = "pad"               # circle
/// center = { x = 100.0, y = 200.0 }
/// radius = 40.0
///
/// [[fields]]
/// name = "keybed"            # polygon
/// points = [[0.0, 0.0], [200.0, 0.0], [200.0, 80.0], [0.0, 80.0]]
/// ```
///
/// In GraphQL the shape is a union (`Shape`); the `region` field on
/// `Field` keeps reporting the bounding box for backwards
/// compatibility.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "async-graphql", derive(async_graphql::Union))]
pub enum Shape {
    /// Axis-aligned rectangle - the historic `Region` bounds.
    Rect(Region),
    /// Closed disk - rotation-invariant, for round UI cards.
    Circle(CircleShape),
    /// Arbitrary vertex ring (concave allowed) - for rotated cards.
    Polygon(PolygonShape),
}

/// Manual `InlineFragments` - the derive's mandatory fallback variant
/// would break the `async-graphql` `Union` derive (no empty variants)
/// when both features compile together.
#[cfg(feature = "cynic")]
impl cynic::QueryFragment for Shape {
    type SchemaType = schema::Shape;
    type VariablesFields = ();
    const TYPE: Option<&'static str> = Some("Shape");

    /// Selects the three member kinds as inline fragments.
    fn query(
        builder: cynic::queries::SelectionBuilder<'_, Self::SchemaType, Self::VariablesFields>,
    ) {
        let mut builder = builder;
        <Region as cynic::QueryFragment>::query(
            builder
                .inline_fragment()
                .on::<schema::Region>()
                .select_children(),
        );
        <CircleShape as cynic::QueryFragment>::query(
            builder
                .inline_fragment()
                .on::<schema::CircleShape>()
                .select_children(),
        );
        <PolygonShape as cynic::QueryFragment>::query(
            builder
                .inline_fragment()
                .on::<schema::PolygonShape>()
                .select_children(),
        );
    }
}

/// The untagged serde impl ignores `__typename` and satisfies the
/// trait's `Deserialize` bound; `deserialize_variant` stays available
/// for typename-driven decode paths.
#[cfg(feature = "cynic")]
impl<'de> cynic::InlineFragments<'de> for Shape {
    fn deserialize_variant<D>(typename: &str, deserializer: D) -> Result<Self, D::Error>
    where
        D: cynic::serde::Deserializer<'de>,
    {
        if Some(typename) == <Region as cynic::QueryFragment>::TYPE {
            return <Region as serde::Deserialize<'de>>::deserialize(deserializer).map(Self::Rect);
        }
        if Some(typename) == <CircleShape as cynic::QueryFragment>::TYPE {
            return <CircleShape as serde::Deserialize<'de>>::deserialize(deserializer)
                .map(Self::Circle);
        }
        if Some(typename) == <PolygonShape as cynic::QueryFragment>::TYPE {
            return <PolygonShape as serde::Deserialize<'de>>::deserialize(deserializer)
                .map(Self::Polygon);
        }
        use serde::de::Error;
        Err(D::Error::custom(format!("Unknown shape type: {typename}")))
    }
}

impl Shape {
    /// Whether `point` lies inside the shape - bounds inclusive, same
    /// semantics as [`Region::contains`].
    pub fn contains(&self, point: &Vec2<Millimeters>) -> bool {
        match self {
            Self::Rect(region) => region.contains(point),
            Self::Circle(circle) => {
                Circle::new(circle.center, circle.radius.as_f64()).contains(point)
            }
            Self::Polygon(polygon) => polygon.polygon().contains_or_touches(point),
        }
    }

    /// The axis-aligned bounding box of the shape - the conservative
    /// region used for disjointness checks and legacy `region`
    /// reporting.
    pub fn bounding_region(&self) -> Region {
        match self {
            Self::Rect(region) => *region,
            Self::Circle(circle) => {
                let radius = circle.radius;
                Region::from(smearor_commons_geometry::Rect::new(
                    Vec2::<Millimeters>::new(
                        circle.center.x - radius.as_f64(),
                        circle.center.y - radius.as_f64(),
                    ),
                    Vec2::<Millimeters>::splat(radius * 2.0),
                ))
            }
            Self::Polygon(polygon) => polygon
                .polygon()
                .bounding_box()
                .map(Region::from)
                .unwrap_or_else(|| Region {
                    x_min: Millimeters::new(0.0),
                    y_min: Millimeters::new(0.0),
                    x_max: Millimeters::new(0.0),
                    y_max: Millimeters::new(0.0),
                }),
        }
    }

    /// Whether the shape is usable as a hit-test region. Rectangles
    /// are always valid (degenerate regions legitimately mark
    /// collapsed zones); circles need a positive radius and finite
    /// center; polygons need a simple, non-degenerate ring.
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Rect(_) => true,
            Self::Circle(circle) => circle.is_valid(),
            Self::Polygon(polygon) => polygon.is_valid(),
        }
    }
}

/// The `async-graphql` `Union` derive generates a `From` impl per
/// member type itself - provide the rectangle conversion manually
/// only when the derive is not compiled.
#[cfg(not(feature = "async-graphql"))]
impl From<Region> for Shape {
    /// The rectangle shape view of a legacy region.
    fn from(region: Region) -> Self {
        Self::Rect(region)
    }
}

impl From<&Shape> for Region {
    /// The bounding box of the shape (GraphQL `Field.region`).
    fn from(shape: &Shape) -> Self {
        shape.bounding_region()
    }
}

#[cfg(test)]
mod tests {
    use super::CircleShape;
    use super::PolygonShape;
    use super::Shape;
    use crate::Region;
    use smearor_commons_geometry::Millimeters;
    use smearor_commons_geometry::Vec2;

    fn region(x_min: f64, y_min: f64, x_max: f64, y_max: f64) -> Region {
        Region {
            x_min: Millimeters::new(x_min),
            y_min: Millimeters::new(y_min),
            x_max: Millimeters::new(x_max),
            y_max: Millimeters::new(y_max),
        }
    }

    #[test]
    fn rect_contains_matches_region_semantics() {
        let shape = Shape::Rect(region(0.0, 0.0, 100.0, 100.0));
        assert!(shape.contains(&Vec2::new(50.0, 50.0)));
        assert!(shape.contains(&Vec2::new(0.0, 0.0)));
        assert!(!shape.contains(&Vec2::new(101.0, 50.0)));
    }

    #[test]
    fn circle_contains_and_bounds() {
        let shape = Shape::Circle(CircleShape {
            center: Vec2::new(100.0, 100.0),
            radius: Millimeters::new(50.0),
        });
        assert!(shape.contains(&Vec2::new(100.0, 100.0)));
        assert!(shape.contains(&Vec2::new(100.0, 150.0)));
        assert!(!shape.contains(&Vec2::new(160.0, 100.0)));
        let bounding = shape.bounding_region();
        assert_eq!(bounding.min(), Vec2::new(50.0, 50.0));
        assert_eq!(bounding.max(), Vec2::new(150.0, 150.0));
    }

    #[test]
    fn polygon_contains_handles_concave_ring() {
        // U-shape: the notch point (5,3) must be outside while the
        // legs surround it.
        let shape = Shape::Polygon(PolygonShape {
            points: [
                (0.0, 0.0),
                (10.0, 0.0),
                (10.0, 10.0),
                (7.0, 10.0),
                (7.0, 4.0),
                (3.0, 4.0),
                (3.0, 10.0),
                (0.0, 10.0),
            ]
            .iter()
            .map(|point| Vec2::new(point.0, point.1))
            .collect(),
        });
        assert!(shape.contains(&Vec2::new(5.0, 1.0)));
        assert!(shape.contains(&Vec2::new(8.5, 8.0)));
        assert!(!shape.contains(&Vec2::new(5.0, 8.0)));
        assert!(!shape.contains(&Vec2::new(20.0, 5.0)));
        assert_eq!(shape.bounding_region().min(), Vec2::new(0.0, 0.0));
        assert_eq!(shape.bounding_region().max(), Vec2::new(10.0, 10.0));
    }

    #[test]
    fn legacy_flat_bounds_deserialize_as_rect() {
        #[derive(Debug, serde::Deserialize)]
        struct Row {
            #[serde(flatten)]
            shape: Shape,
        }
        let row: Row = toml::from_str(
            r#"
            x_min = 0.0
            y_min = 0.0
            x_max = 100.0
            y_max = 100.0
            "#,
        )
        .expect("legacy bounds parse as rect");
        assert!(matches!(row.shape, Shape::Rect(_)));
    }

    #[test]
    fn circle_and_polygon_parse_from_flattened_fields() {
        #[derive(Debug, serde::Deserialize)]
        struct Row {
            #[serde(flatten)]
            shape: Shape,
        }
        let circle: Row = toml::from_str("center = { x = 10.0, y = 20.0 }\nradius = 5.0\n")
            .expect("circle parses");
        assert!(matches!(circle.shape, Shape::Circle(_)));
        let polygon: Row = toml::from_str("points = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]\n")
            .expect("polygon parses");
        assert!(matches!(polygon.shape, Shape::Polygon(_)));
    }
}
