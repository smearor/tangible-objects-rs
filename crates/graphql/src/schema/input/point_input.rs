//! `PointInput` - a 2D point wire DTO of `Vec2<Millimeters>`,
//! the input counterpart of the `Point` object type.

use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Vec2;

/// Input for a point in millimeters.
#[derive(async_graphql::InputObject)]
pub(crate) struct PointInput {
    /// X coordinate.
    x: Millimeters,
    /// Y coordinate.
    y: Millimeters,
}

impl From<&PointInput> for Vec2<Millimeters> {
    /// Projects the wire point into the domain vector.
    fn from(input: &PointInput) -> Self {
        Self::new(input.x.into(), input.y.into())
    }
}

#[cfg(test)]
impl PointInput {
    /// Test-only constructor for sibling input modules' tests.
    pub(crate) fn test_point(x: f64, y: f64) -> Self {
        Self {
            x: Millimeters(x),
            y: Millimeters(y),
        }
    }
}
