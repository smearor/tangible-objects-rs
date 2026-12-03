//! `StrokePolyline` - one finger's gesture path (template or live
//! trajectory), normalized for corridor matching.

use serde::Deserialize;
use serde::Serialize;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Polyline;
use smearor_commons_geometry::Vec2;

/// Samples per resampled stroke - enough to keep shape detail,
/// cheap enough to run the Fréchet scan per frame (SPELLS.md).
pub const STROKE_SAMPLES: usize = 64;

/// How close a sample must land to an earlier one to count as a
/// path revisit, in normalized millimeters (20 % of the reference
/// extent). Deliberately NOT the match corridor - a loose corridor
/// can span most of the shape and would mark everything a revisit.
pub const RETRACE_RADIUS_MM: f64 = 12.0;

/// A stroke as an ordered polyline in millimeters.
///
/// Templates live in *pattern space*: origin at the first point,
/// optionally uniformly scaled to a reference extent. Live
/// trajectories are normalized the same way before matching.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StrokePolyline {
    /// Ordered stroke points in millimeters.
    #[serde(with = "smearor_commons_geometry::serde_points")]
    pub points: Vec<Vec2<Millimeters>>,
}

impl StrokePolyline {
    /// Wraps points as a stroke.
    pub fn new(points: Vec<Vec2<Millimeters>>) -> Self {
        Self { points }
    }

    /// Resamples the stroke to `STROKE_SAMPLES` evenly spaced points
    /// along its arc length (kills sampling-rate noise; the
    /// $-family recognizers' canonical step).
    pub fn resampled(&self) -> Self {
        Self::new(
            Polyline::new(self.points.clone())
                .resampled(STROKE_SAMPLES)
                .into(),
        )
    }

    /// Translates the stroke so its first point sits at the origin
    /// (position-free matching - a spell is drawable anywhere).
    pub fn translated_to_origin(&self) -> Self {
        Self::new(
            Polyline::new(self.points.clone())
                .translated_to_origin()
                .into(),
        )
    }

    /// Uniformly scales the stroke so its extent (max distance from
    /// the origin point) becomes `reference` millimeters.
    pub fn scaled_to(&self, reference: Millimeters) -> Self {
        let extent = self
            .points
            .iter()
            .map(|p| p.distance(&Vec2::ZERO).as_f64())
            .fold(0.0_f64, f64::max);
        if extent < 1e-6 {
            return self.clone();
        }
        let factor = reference.as_f64() / extent;
        Self::new(
            self.points
                .iter()
                .map(|p| Vec2::<Millimeters>::new(p.x * factor, p.y * factor))
                .collect(),
        )
    }

    /// The normalization applied to both template and trajectory
    /// before corridor matching: translate to origin, optionally
    /// scale to the template's reference extent.
    pub fn normalized(&self, reference: Millimeters, scale: bool) -> Self {
        let translated = self.translated_to_origin();
        if scale {
            translated.scaled_to(reference)
        } else {
            translated
        }
    }

    /// Discrete Fréchet distance to `other` - the maximum leash the
    /// worst point-pair needs when both paths are walked with
    /// monotonic progress (SPELLS.md's corridor primitive: tolerates
    /// speed differences while enforcing direction and shape).
    pub fn frechet(&self, other: &Self) -> Millimeters {
        let n = self.points.len();
        let m = other.points.len();
        if n == 0 || m == 0 {
            return Millimeters::new(f64::INFINITY);
        }
        // Rolling rows - O(n*m) time, O(m) space.
        let mut prev = vec![f64::INFINITY; m];
        let mut cur = vec![f64::INFINITY; m];
        for (i, point) in self.points.iter().enumerate() {
            for (j, o) in other.points.iter().enumerate() {
                let d = point.distance(o).as_f64();
                cur[j] = if i == 0 && j == 0 {
                    d
                } else {
                    let best = (if i > 0 { prev[j] } else { f64::INFINITY })
                        .min(if j > 0 { prev[j - 1] } else { f64::INFINITY })
                        .min(if j > 0 { cur[j - 1] } else { f64::INFINITY });
                    d.max(best)
                };
            }
            std::mem::swap(&mut prev, &mut cur);
        }
        Millimeters::new(prev[m - 1])
    }

    /// Free-endpoint discrete Fréchet distance - the minimum leash
    /// covering all of `self` against *some prefix* of `other`: the
    /// dynamic program walks the full `self` path but may stop at
    /// any `other` point. The "can this still be the beginning of
    /// the template" check a live candidacy needs - a result above
    /// the corridor means no Fréchet alignment within it is
    /// possible, so the spell cannot match anymore.
    pub fn prefix_frechet(&self, other: &Self) -> Millimeters {
        let n = self.points.len();
        let m = other.points.len();
        if n == 0 || m == 0 {
            return Millimeters::new(f64::INFINITY);
        }
        let mut prev = vec![f64::INFINITY; m];
        let mut cur = vec![f64::INFINITY; m];
        for (i, point) in self.points.iter().enumerate() {
            for (j, o) in other.points.iter().enumerate() {
                let d = point.distance(o).as_f64();
                cur[j] = if i == 0 && j == 0 {
                    d
                } else {
                    let best = (if i > 0 { prev[j] } else { f64::INFINITY })
                        .min(if j > 0 { prev[j - 1] } else { f64::INFINITY })
                        .min(if j > 0 { cur[j - 1] } else { f64::INFINITY });
                    d.max(best)
                };
            }
            std::mem::swap(&mut prev, &mut cur);
        }
        // The walk may end anywhere on the template - the minimum
        // over the last `self` row is the best prefix alignment.
        Millimeters::new(prev.iter().copied().fold(f64::INFINITY, f64::min))
    }

    /// Fraction of samples that land within `radius` of an earlier
    /// sample at least `2*radius` of arc length back - how much the
    /// path doubles back onto itself. A circle only retraces at its
    /// very end; a stroke that turns around mid-path retraces ~half
    /// its points. [`crate::Spell::live_viable`] compares this
    /// against the template's own retrace ratio so legitimately
    /// self-overlapping templates (U-legs, figure-eights) stay
    /// matchable while an out-and-back stroke gets evicted - a
    /// prefix check alone cannot see topology, only distances.
    /// `radius` should be [`RETRACE_RADIUS_MM`], not the match
    /// corridor - a corridor spanning most of the shape would mark
    /// everything a revisit. The look-back is measured in arc
    /// length, not index gap - dense straight segments must not
    /// count as backtracking.
    pub fn retrace_ratio(&self, radius: Millimeters) -> f64 {
        if self.points.is_empty() {
            return 0.0;
        }
        // Arc distance covered at each sample - a revisit only
        // counts against positions far enough along the path back.
        let mut arc = Vec::with_capacity(self.points.len());
        arc.push(0.0_f64);
        for window in self.points.windows(2) {
            arc.push(arc.last().copied().unwrap_or(0.0) + window[0].distance(&window[1]).as_f64());
        }
        let min_arc = radius.as_f64() * 2.0;
        let retraced = self
            .points
            .iter()
            .enumerate()
            .filter(|(index, point)| {
                self.points[..*index]
                    .iter()
                    .enumerate()
                    .any(|(earlier_index, earlier)| {
                        arc[*index] - arc[earlier_index] >= min_arc
                            && point.distance(earlier).as_f64() <= radius.as_f64()
                    })
            })
            .count();
        retraced as f64 / self.points.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::StrokePolyline;
    use smearor_commons_geometry::Vec2;

    fn stroke(coords: &[(f64, f64)]) -> StrokePolyline {
        StrokePolyline::new(coords.iter().map(|&(x, y)| Vec2::new(x, y)).collect())
    }

    #[test]
    fn identical_strokes_have_zero_frechet() {
        let a = stroke(&[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)]);
        let resampled_a = a.resampled();
        assert!(resampled_a.frechet(&resampled_a).as_f64() < 1e-9);
    }

    #[test]
    fn same_shape_elsewhere_matches_after_translation() {
        let template = stroke(&[(0.0, 0.0), (10.0, 0.0)])
            .resampled()
            .translated_to_origin();
        let shifted = stroke(&[(100.0, 50.0), (110.0, 50.0)])
            .resampled()
            .translated_to_origin();
        assert!(template.frechet(&shifted).as_f64() < 0.5);
    }

    #[test]
    fn different_shape_fails_corridor() {
        let a = stroke(&[(0.0, 0.0), (50.0, 0.0)]).resampled();
        let b = stroke(&[(0.0, 0.0), (0.0, 50.0)]).resampled();
        assert!(a.frechet(&b).as_f64() > 20.0);
    }

    #[test]
    fn scaled_copy_matches_with_scale_normalization() {
        let a = stroke(&[(0.0, 0.0), (10.0, 5.0), (20.0, 0.0)]).resampled();
        let big = stroke(&[(0.0, 0.0), (20.0, 10.0), (40.0, 0.0)]).resampled();
        let an = a.normalized(20.0.into(), true);
        let bn = big.normalized(20.0.into(), true);
        assert!(an.frechet(&bn).as_f64() < 1.0);
    }

    #[test]
    fn direction_matters() {
        let a = stroke(&[(0.0, 0.0), (50.0, 0.0)]).resampled();
        let b = stroke(&[(50.0, 0.0), (0.0, 0.0)]).resampled();
        // Reversed direction: Frechet enforces monotonic progress -
        // the distance is the stroke length, not zero.
        assert!(a.frechet(&b).as_f64() > 40.0);
    }

    #[test]
    fn prefix_of_template_scores_near_zero() {
        let template = stroke(&[(0.0, 0.0), (30.0, 40.0), (60.0, 0.0)]).resampled();
        let partial = stroke(&[(0.0, 0.0), (30.0, 40.0)]).resampled();
        // The live half of the V hugs the template's first leg -
        // the free endpoint must not count the uncovered rest.
        assert!(partial.prefix_frechet(&template).as_f64() < 1.0);
    }

    #[test]
    fn deviating_prefix_fails_corridor() {
        let template = stroke(&[(0.0, 0.0), (30.0, 40.0), (60.0, 0.0)]).resampled();
        let wrong = stroke(&[(0.0, 0.0), (0.0, 50.0)]).resampled();
        assert!(wrong.prefix_frechet(&template).as_f64() > 20.0);
    }
}
