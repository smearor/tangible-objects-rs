use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::QuarterTurn;
use smearor_commons_geometry::Turn;
use smearor_commons_geometry::Vec2;
use std::fmt;
use std::str::FromStr;

#[cfg(feature = "cynic")]
use crate::schema;
#[cfg(not(feature = "cynic"))]
use serde::Deserialize;
#[cfg(not(feature = "cynic"))]
use serde::Serialize;

/// Quarter-turn rotation of the *display output* relative to the touch
/// panel's native orientation.
///
/// The evdev device always reports sensor coordinates in the panel's
/// physical landscape frame - rotating the picture (e.g. GNOME portrait
/// mode) does not rotate the input stream. `DisplayRotation` bridges the
/// two: applied to millimeter positions before the mm-to-pixel scale so
/// rendered contacts match what the user sees on the rotated screen.
///
/// The direction is **clockwise as seen by the viewer**: `Deg90` is the
/// panel's native landscape top edge displayed on the viewer's right.
/// When the desktop is rotated the other way, use `Deg270`.
///
/// The geometry lives on [`QuarterTurn`]; this enum carries the
/// cynic/serde wire shape for the display domain.
#[derive(Debug, Copy, Clone, Eq, PartialEq, Default)]
#[cfg_attr(not(feature = "cynic"), derive(Serialize, Deserialize))]
#[cfg_attr(feature = "async-graphql", derive(async_graphql::Enum))]
#[cfg_attr(feature = "cynic", derive(cynic::Enum))]
#[cfg_attr(
    feature = "cynic",
    cynic(
        schema_path = "../graphql/schema.graphql",
        rename_all = "SCREAMING_SNAKE_CASE"
    )
)]
// Under `cynic` the derive owns serde (SCREAMING_SNAKE wire form
// matching the schema); without it, serde serializes the Rust variant
// names - same convention as `FilterMode`.
pub enum DisplayRotation {
    /// Display orientation matches the panel's native orientation.
    #[default]
    #[cfg_attr(feature = "cynic", cynic(rename = "DEG_0"))]
    Deg0,
    /// Display rotated 90° clockwise relative to the panel.
    #[cfg_attr(feature = "cynic", cynic(rename = "DEG_90"))]
    Deg90,
    /// Display upside down relative to the panel.
    #[cfg_attr(feature = "cynic", cynic(rename = "DEG_180"))]
    Deg180,
    /// Display rotated 270° clockwise relative to the panel.
    #[cfg_attr(feature = "cynic", cynic(rename = "DEG_270"))]
    Deg270,
}

impl DisplayRotation {
    /// Whether the quarter turn swaps the surface's width and height.
    pub fn swaps_axes(self) -> bool {
        QuarterTurn::from(self).swaps_axes()
    }

    /// The rotation undoing this one - `Deg0`/`Deg180` are their own
    /// inverses, the two quarter turns swap.
    pub fn inverse(self) -> Self {
        QuarterTurn::from(self).inverse().into()
    }

    /// Rotates a millimeter position inside the `bounds` surface into
    /// the displayed orientation. The surface bounds swap when the
    /// quarter turn swaps axes - the caller uses the returned position
    /// against `(bounds.y, bounds.x)` in that case.
    pub fn apply(self, pos: Vec2<Millimeters>, bounds: Vec2<Millimeters>) -> Vec2<Millimeters> {
        QuarterTurn::from(self).apply(pos, bounds)
    }
}

/// The display rotation as a technical [`QuarterTurn`].
impl From<DisplayRotation> for QuarterTurn {
    fn from(rotation: DisplayRotation) -> Self {
        match rotation {
            DisplayRotation::Deg0 => Self::Deg0,
            DisplayRotation::Deg90 => Self::Deg90,
            DisplayRotation::Deg180 => Self::Deg180,
            DisplayRotation::Deg270 => Self::Deg270,
        }
    }
}

/// A technical [`QuarterTurn`] as a display rotation (identical
/// geometry, different wire shape).
impl From<QuarterTurn> for DisplayRotation {
    fn from(turn: QuarterTurn) -> Self {
        match turn {
            QuarterTurn::Deg0 => Self::Deg0,
            QuarterTurn::Deg90 => Self::Deg90,
            QuarterTurn::Deg180 => Self::Deg180,
            QuarterTurn::Deg270 => Self::Deg270,
        }
    }
}

impl fmt::Display for DisplayRotation {
    /// The degrees spelling accepted by [`FromStr`].
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        QuarterTurn::from(*self).fmt(f)
    }
}

impl FromStr for DisplayRotation {
    type Err = String;

    /// Accepts the quarter-turn values `0`, `90`, `180` or `270`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse::<QuarterTurn>()
            .map(Self::from)
            .map_err(|_| format!("invalid display rotation '{s}' - use 0, 90, 180 or 270"))
    }
}

#[cfg(test)]
mod tests {
    use super::DisplayRotation;
    use smearor_commons_geometry::Millimeters;
    use smearor_commons_geometry::Vec2;

    #[test]
    fn quarter_turns_rotate_inside_bounds() {
        let bounds = Vec2::<Millimeters>::new(400.0, 300.0);
        let pos = Vec2::<Millimeters>::new(100.0, 50.0);

        let deg90 = DisplayRotation::Deg90.apply(pos, bounds);
        assert!((deg90.x - 50.0).abs() < 1e-9, "x becomes y");
        assert!((deg90.y - 300.0).abs() < 1e-9, "y becomes w - x");

        let deg180 = DisplayRotation::Deg180.apply(pos, bounds);
        assert!((deg180.x - 300.0).abs() < 1e-9);
        assert!((deg180.y - 250.0).abs() < 1e-9);

        let deg270 = DisplayRotation::Deg270.apply(pos, bounds);
        assert!((deg270.x - 250.0).abs() < 1e-9, "x becomes h - y");
        assert!((deg270.y - 100.0).abs() < 1e-9, "y becomes x");
    }

    #[test]
    fn quarter_turns_swap_axes() {
        assert!(DisplayRotation::Deg90.swaps_axes());
        assert!(DisplayRotation::Deg270.swaps_axes());
        assert!(!DisplayRotation::Deg0.swaps_axes());
        assert!(!DisplayRotation::Deg180.swaps_axes());
    }

    #[test]
    fn display_round_trips_parsing() {
        for deg in ["0", "90", "180", "270"] {
            let rotation: DisplayRotation = deg.parse().expect("valid degree");
            assert_eq!(rotation.to_string(), deg);
        }
        assert!("45".parse::<DisplayRotation>().is_err());
    }
}
