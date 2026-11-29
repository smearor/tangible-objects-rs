use serde::Deserialize;
use serde::Serialize;

use crate::DisplayRotation;
use crate::RawAxisValue;
use crate::Region;
use crate::SurfaceFit;
use smearor_commons_geometry::Fraction;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::Rect;
use smearor_commons_geometry::UnitsPerMm;
use smearor_commons_geometry::Vec2;
use smearor_commons_layout::Seat;
use smearor_commons_layout::SeatPose;
use smearor_commons_layout::TableSide;

/// Device calibration: converts raw device coordinates into millimeters.
///
/// `x_res`/`y_res` are the `resolution` fields of `ABS_MT_POSITION_X/Y`
/// (units per millimeter) read from evdev `ABS_INFO` or an `evtest` header.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    /// Device units per millimeter on the X axis.
    pub x_res: UnitsPerMm,
    /// Device units per millimeter on the Y axis.
    pub y_res: UnitsPerMm,
    /// Minimum raw X value reported by the device.
    pub x_min: RawAxisValue,
    /// Maximum raw X value reported by the device.
    pub x_max: RawAxisValue,
    /// Minimum raw Y value reported by the device.
    pub y_min: RawAxisValue,
    /// Maximum raw Y value reported by the device.
    pub y_max: RawAxisValue,
}

impl Calibration {
    /// Creates a calibration without bounds information.
    pub fn new(x_res: impl Into<UnitsPerMm>, y_res: impl Into<UnitsPerMm>) -> Self {
        Self {
            x_res: x_res.into(),
            y_res: y_res.into(),
            x_min: RawAxisValue::new(0.0),
            x_max: RawAxisValue::new(0.0),
            y_min: RawAxisValue::new(0.0),
            y_max: RawAxisValue::new(0.0),
        }
    }

    /// Creates a calibration including the device's raw axis bounds.
    pub fn with_bounds(
        x_res: impl Into<UnitsPerMm>,
        y_res: impl Into<UnitsPerMm>,
        x_min: impl Into<RawAxisValue>,
        x_max: impl Into<RawAxisValue>,
        y_min: impl Into<RawAxisValue>,
        y_max: impl Into<RawAxisValue>,
    ) -> Self {
        Self {
            x_res: x_res.into(),
            y_res: y_res.into(),
            x_min: x_min.into(),
            x_max: x_max.into(),
            y_min: y_min.into(),
            y_max: y_max.into(),
        }
    }

    /// Converts a raw device coordinate into millimeters.
    pub fn to_mm(&self, raw: Vec2<RawAxisValue>) -> Vec2<Millimeters> {
        Vec2::new(raw.x / self.x_res.as_f64(), raw.y / self.y_res.as_f64())
    }

    /// Physical width of the touch surface in millimeters.
    pub fn width_mm(&self) -> Millimeters {
        if self.x_res.as_f64() > 0.0 {
            Millimeters::new((self.x_max - self.x_min) / self.x_res)
        } else {
            Millimeters::new(0.0)
        }
    }

    /// Physical height of the touch surface in millimeters.
    pub fn height_mm(&self) -> Millimeters {
        if self.y_res.as_f64() > 0.0 {
            Millimeters::new((self.y_max - self.y_min) / self.y_res)
        } else {
            Millimeters::new(0.0)
        }
    }

    /// The virtual seat pose a touch at `pos` implies: the nearest
    /// calibrated edge carries it, the touch's fraction along that
    /// edge pins `offset`, and the seat faces the table's inside
    /// ([`TableSide`]'s canonical orientation). Within
    /// [`crate::CORNER_SNAP`] of a corner the seat re-anchors to it and
    /// faces the diagonal instead.
    pub fn seat_pose_at(&self, pos: Vec2<Millimeters>) -> SeatPose {
        let bounds = Rect::new(
            Vec2::<Millimeters>::ZERO,
            Vec2::from_mm(self.width_mm(), self.height_mm()),
        );
        let side = TableSide::nearest_edge(pos, bounds);
        let offset = match side {
            TableSide::Bottom | TableSide::Top => Fraction::new(pos.x / self.width_mm().as_f64()),
            TableSide::Left | TableSide::Right => Fraction::new(pos.y / self.height_mm().as_f64()),
        };
        let pose = SeatPose::new(
            Seat::at(side, offset.clamped()),
            side.to_quarter_turn().to_rotation_rad(),
        );
        SeatPose::new(
            pose.seat.corner_snapped(crate::CORNER_SNAP),
            pose.corner_snapped_orientation(crate::CORNER_SNAP),
        )
    }

    /// The whole usable surface as a [`crate::Region`] in millimeters -
    /// the bounds edge-ghost and zone filtering refer to.
    pub fn surface_region(&self) -> Region {
        Region {
            x_min: Millimeters::new(self.x_min.as_f64() / self.x_res.as_f64()),
            y_min: Millimeters::new(self.y_min.as_f64() / self.y_res.as_f64()),
            x_max: Millimeters::new(self.x_max.as_f64() / self.x_res.as_f64()),
            y_max: Millimeters::new(self.y_max.as_f64() / self.y_res.as_f64()),
        }
    }

    /// The [`SurfaceFit`] mapping this calibrated surface onto a
    /// `screen_w` × `screen_h` display area under `rotation` - the
    /// shared mm↔px transform renderers *and* hit-tests use (the fit's
    /// `unmap` is the pixel→millimeter direction card hit-testing and
    /// safe-area footprints need).
    pub fn surface_fit(&self, area: Vec2<Pixels>, rotation: DisplayRotation) -> SurfaceFit {
        SurfaceFit::new(
            Vec2::from_mm(self.width_mm(), self.height_mm()),
            area,
            rotation,
        )
    }

    /// Maps a millimeter coordinate onto screen pixels.
    ///
    /// `rotation` first turns the position into the displayed orientation
    /// (the evdev stream always speaks the panel's native frame); the
    /// result is then scaled *uniformly* - the largest factor fitting the
    /// surface into the display `area`, letterboxed centered, so figures
    /// keep their physical aspect instead of stretching when panel and
    /// screen aspects differ. Returns `(0.0, 0.0)` when no
    /// bounds/resolution are available.
    pub fn mm_to_screen(
        &self,
        pos: Vec2<Millimeters>,
        area: Vec2<Pixels>,
        rotation: DisplayRotation,
    ) -> Vec2<Pixels> {
        if self.width_mm().as_f64() <= 0.0 || self.height_mm().as_f64() <= 0.0 {
            return Vec2::ZERO;
        }
        let local =
            pos - Vec2::<Millimeters>::new(self.x_min / self.x_res, self.y_min / self.y_res);
        self.surface_fit(area, rotation).map(local)
    }

    /// A millimeter radius expressed in screen pixels - the mean of
    /// both axis probe distances, so the result is invariant under
    /// display rotation (axis-aligned component projections collapse
    /// at quarter turns).
    pub fn mm_radius_to_screen(
        &self,
        center: Vec2<Millimeters>,
        radius: Millimeters,
        area: Vec2<Pixels>,
        rotation: DisplayRotation,
    ) -> Pixels {
        let screen_center = self.mm_to_screen(center, area, rotation);
        let r = radius.as_f64();
        let rx = self
            .mm_to_screen(center + Vec2::new(r, 0.0), area, rotation)
            .distance(&screen_center);
        let ry = self
            .mm_to_screen(center + Vec2::new(0.0, r), area, rotation)
            .distance(&screen_center);
        (rx + ry) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::Calibration;
    use crate::RawAxisValue;
    use smearor_commons_geometry::Vec2;

    #[test]
    fn raw_coordinate_converts_to_mm() {
        let cal = Calibration::new(4.0, 2.0);
        let mm = cal.to_mm(Vec2::<RawAxisValue>::new(40.0, 20.0));
        assert!((mm.x - 10.0).abs() < 1e-9);
        assert!((mm.y - 10.0).abs() < 1e-9);
    }

    #[test]
    fn bounds_yield_physical_dimensions() {
        let cal = Calibration::with_bounds(10.0, 10.0, 0.0, 2000.0, 0.0, 1000.0);
        assert!((cal.width_mm().as_f64() - 200.0).abs() < 1e-9);
        assert!((cal.height_mm().as_f64() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn missing_resolution_yields_zero_dimensions() {
        let cal = Calibration::new(0.0, 0.0);
        assert_eq!(cal.width_mm().as_f64(), 0.0);
        assert_eq!(cal.height_mm().as_f64(), 0.0);
    }
}
