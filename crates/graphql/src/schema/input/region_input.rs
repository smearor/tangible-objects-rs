//! `RegionInput` - a bounding-box wire DTO of [`Region`], shared by
//! spell-arming zones.

use smearor_commons_geometry::Millimeters;
use tangible_objects_model::Region;

/// Input for a bounding-box region in millimeters.
#[derive(async_graphql::InputObject)]
pub(crate) struct RegionInput {
    /// Lower x bound.
    x_min: Millimeters,
    /// Lower y bound.
    y_min: Millimeters,
    /// Upper x bound.
    x_max: Millimeters,
    /// Upper y bound.
    y_max: Millimeters,
}

impl From<&RegionInput> for Region {
    /// Projects the wire input into the domain region.
    fn from(input: &RegionInput) -> Self {
        Self {
            x_min: input.x_min,
            y_min: input.y_min,
            x_max: input.x_max,
            y_max: input.y_max,
        }
    }
}

#[cfg(test)]
impl RegionInput {
    /// Test-only constructor for sibling input modules' tests.
    pub(crate) fn test_rect(x_min: f64, y_min: f64, x_max: f64, y_max: f64) -> Self {
        Self {
            x_min: Millimeters(x_min),
            y_min: Millimeters(y_min),
            x_max: Millimeters(x_max),
            y_max: Millimeters(y_max),
        }
    }
}
