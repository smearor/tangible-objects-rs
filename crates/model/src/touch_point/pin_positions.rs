use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::Serializer;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Vec2;
use std::ops::Deref;

/// Positions of a figure's contact pins in surface millimeters.
///
/// Carried live on [`crate::TrackedTangible`] (`pins` - every bound
/// slot resolved to its current contact position, in touch order) and
/// as reference geometry on [`crate::ProfileInfo`] (`points` - the
/// trained `points` array). Serializes as flat `[x0, y0, ...]` pairs -
/// the `RegisterPatternInput.points` wire convention.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PinPositions(pub Vec<Vec2<Millimeters>>);

impl PinPositions {
    /// Flat `[x0, y0, ...]` pairs - the `RegisterPatternInput.points`
    /// wire convention.
    pub fn to_flat(&self) -> Vec<Millimeters> {
        self.0
            .iter()
            .flat_map(|point| [Millimeters::new(point.x), Millimeters::new(point.y)])
            .collect()
    }
}

impl From<Vec<Vec2<Millimeters>>> for PinPositions {
    /// A position vector IS a pin position set.
    fn from(points: Vec<Vec2<Millimeters>>) -> Self {
        Self(points)
    }
}

impl FromIterator<Vec2<Millimeters>> for PinPositions {
    /// Collecting positions yields a pin position set.
    fn from_iter<I: IntoIterator<Item = Vec2<Millimeters>>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl Serialize for PinPositions {
    /// Flat `[x0, y0, ...]` pairs (`ad` on D-Bus, number array on
    /// JSON).
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().flat_map(|point| [point.x, point.y]))
    }
}

impl<'de> Deserialize<'de> for PinPositions {
    /// Reads flat `[x0, y0, ...]` pairs - a trailing odd value is
    /// dropped.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let flat = Vec::<f64>::deserialize(deserializer)?;
        Ok(flat
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[x, y]| Vec2::new(x, y))
            .collect())
    }
}

impl Deref for PinPositions {
    type Target = [Vec2<Millimeters>];

    /// Pin position sets deref to their position slice.
    fn deref(&self) -> &[Vec2<Millimeters>] {
        &self.0
    }
}
