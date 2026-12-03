//! `Spell` - a named multi-finger gesture: per-finger template
//! strokes plus a matching corridor (SPELLS.md).

use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Vec2;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;

use crate::PointSet;

use super::FingerCount;
use super::RETRACE_RADIUS_MM;
use super::SpellArming;
use super::SpellDiagnostics;
use super::SpellName;
use super::StrokePolyline;
use super::StrokeScore;

/// Reference extent scale-normalized strokes are matched at.
pub const REFERENCE_EXTENT_MM: f64 = 60.0;

/// Slack the live-viability retrace check grants the live stroke
/// over its template (`retrace_ratio(live) ≤ retrace_ratio
/// (template) + margin`). Sampling jitter around hairpins counts
/// as a little extra retrace; going out and back over your own
/// path does not (a crescent retraces ~half its points, a circle
/// only its closing tip).
const RETRACE_MARGIN: f64 = 0.15;

/// A trainable, registrable gesture definition.
///
/// Serialized from `spells.d/*.toml`:
///
/// ```toml
/// name = "Pentagram"
/// fingers = 2
/// corridor = 12.0
/// scale_invariant = true
/// [[strokes]]
/// points = [[0.0, 0.0], [30.0, 40.0], [60.0, 0.0]]
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Spell {
    /// Identity - addresses the spell for unregister and the store.
    pub name: SpellName,
    /// Simultaneous contacts the gesture uses - must equal
    /// `strokes.len()` (validated on load/match).
    pub fingers: FingerCount,
    /// Max per-stroke deviation (discrete Fréchet) in millimeters.
    pub corridor: Millimeters,
    /// Whether the gesture may be drawn larger/smaller than the
    /// template (scale-normalizes both sides before matching).
    #[serde(default = "default_scale_invariant")]
    pub scale_invariant: bool,
    /// Whether the spell participates in matching
    /// (`enabled = false` in TOML keeps it registered but inert).
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// Per-finger template strokes in pattern space (origin at the
    /// first point, mm).
    pub strokes: Vec<StrokePolyline>,
    /// How the gesture is initiated (SPELLS.md's Einläutung
    /// phase) - `arming = "free"` defers to the prefix-gated
    /// fallback.
    #[serde(default = "default_arming")]
    pub arming: SpellArming,
}

/// Spells are scale-invariant by default (SPELLS.md).
fn default_scale_invariant() -> bool {
    true
}

/// Default enabled state (`enabled = true`).
fn default_enabled() -> bool {
    true
}

/// Default arming - `free` keeps old TOMLs working (they gain an
/// explicit `[arming]` section when the trigger is known).
fn default_arming() -> SpellArming {
    SpellArming::Free
}

impl Spell {
    /// The best score across all finger→stroke assignments - the
    /// worst per-stroke Fréchet after normalization; `None` when the
    /// trajectory count doesn't equal `fingers`.
    ///
    /// `trajectories` are live stroke polylines in surface
    /// millimeters. A score ≤ `corridor` is a match.
    pub fn try_match(&self, trajectories: &[Vec<Vec2<Millimeters>>]) -> Option<Millimeters> {
        self.diagnostics(trajectories).map(|diag| diag.score)
    }

    /// Same evaluation as [`Self::try_match`], retaining the winning
    /// assignment's per-stroke deviations for SPELLS.md's debug view.
    /// `None` under the same conditions (disabled spell, finger-count
    /// mismatch); the returned `matched` flag reports the corridor
    /// verdict so near-misses surface how far they were off.
    pub fn diagnostics(&self, trajectories: &[Vec<Vec2<Millimeters>>]) -> Option<SpellDiagnostics> {
        if !self.enabled || trajectories.len() != self.fingers.as_usize() {
            return None;
        }
        let reference = Millimeters::new(REFERENCE_EXTENT_MM);
        let templates: Vec<StrokePolyline> = self
            .strokes
            .iter()
            .map(|stroke| {
                stroke
                    .resampled()
                    .normalized(reference, self.scale_invariant)
            })
            .collect();
        let normalized: Vec<StrokePolyline> = trajectories
            .iter()
            .map(|traj| {
                StrokePolyline::new(traj.clone())
                    .resampled()
                    .normalized(reference, self.scale_invariant)
            })
            .collect();
        // k! assignments - tiny for k <= 5 fingers.
        let mut perm: Vec<usize> = (0..templates.len()).collect();
        let mut best = f64::INFINITY;
        let mut best_strokes = Vec::new();
        permute(&mut perm, 0, &mut |p| {
            let scores: Vec<StrokeScore> = p
                .iter()
                .enumerate()
                .map(|(finger, &stroke_index)| StrokeScore {
                    template: stroke_index,
                    score: normalized[finger].frechet(&templates[stroke_index]),
                })
                .collect();
            let score = scores
                .iter()
                .map(|stroke| stroke.score.as_f64())
                .fold(0.0_f64, f64::max);
            if score < best {
                best = score;
                best_strokes = scores;
            }
        });
        let score = Millimeters::new(best);
        let constellation_ok = self.constellation_ok(trajectories);
        Some(SpellDiagnostics {
            name: self.name.clone(),
            corridor: self.corridor,
            score,
            matched: score.as_f64() <= self.corridor.as_f64() && constellation_ok,
            constellation_ok,
            strokes: best_strokes,
        })
    }

    /// Whether the in-progress strokes can still end inside the
    /// corridor - the "still in the race" check a live candidacy
    /// needs. `trajectories` are the episode's live polylines
    /// (count may still grow toward `fingers`); every live stroke
    /// must match *some* template stroke as a free-endpoint Fréchet
    /// prefix within `corridor`, under the same normalization the
    /// post-hoc matcher applies, and must not retrace its own path
    /// more than that template does (a Fréchet prefix is blind to
    /// backtracking - distances only - so an out-and-back stroke
    /// could wait inside a wide corridor forever). A necessary
    /// condition, not a guaranteed match - strokes can still fail
    /// the full walk or the assignment later.
    pub fn live_viable(&self, trajectories: &[Vec<Vec2<Millimeters>>]) -> bool {
        if !self.enabled || trajectories.is_empty() || trajectories.len() > self.fingers.as_usize()
        {
            return false;
        }
        if !self.constellation_ok(trajectories) {
            return false;
        }
        let reference = Millimeters::new(REFERENCE_EXTENT_MM);
        let templates: Vec<StrokePolyline> = self
            .strokes
            .iter()
            .map(|stroke| {
                stroke
                    .resampled()
                    .normalized(reference, self.scale_invariant)
            })
            .collect();
        trajectories.iter().all(|trajectory| {
            let live = StrokePolyline::new(trajectory.clone())
                .resampled()
                .normalized(reference, self.scale_invariant);
            templates.iter().any(|template| {
                live.prefix_frechet(template).as_f64() <= self.corridor.as_f64()
                    && live.retrace_ratio(Millimeters::new(RETRACE_RADIUS_MM))
                        <= template.retrace_ratio(Millimeters::new(RETRACE_RADIUS_MM))
                            + RETRACE_MARGIN
            })
        })
    }

    /// Shared gate for live and post-hoc checks: the episode's
    /// finger-down points must be a physically plausible two-hand
    /// constellation ([`super::plausible_hands`]) that still fits
    /// the template's start constellation inside the corridor.
    fn constellation_ok(&self, trajectories: &[Vec<Vec2<Millimeters>>]) -> bool {
        let starts: Vec<Vec2<Millimeters>> = trajectories
            .iter()
            .filter_map(|trajectory| trajectory.first().copied())
            .collect();
        if starts.len() != trajectories.len() {
            return false;
        }
        super::plausible_hands(&starts) && self.constellation_viable(&starts)
    }

    /// Whether the live finger-down positions can still complete
    /// the template constellation: some k-element subset of the
    /// template's start points must have the same sorted
    /// pairwise-distance fingerprint as the live starts inside the
    /// corridor (`scale_invariant` first fits the constellation's
    /// scale via the median distance ratio; the corridor scales
    /// with it like the stroke extent does). A single point carries
    /// no constellation and always passes.
    fn constellation_viable(&self, starts: &[Vec2<Millimeters>]) -> bool {
        let templates: Vec<Vec2<Millimeters>> = self
            .strokes
            .iter()
            .filter_map(|stroke| stroke.points.first().copied())
            .collect();
        if starts.len() < 2 || templates.len() < 2 {
            return true;
        }
        if starts.len() > templates.len() || templates.len() > 20 {
            return false;
        }
        let live = PointSet::new(starts).distances();
        let n = templates.len();
        (0u32..(1 << n)).any(|mask| {
            if mask.count_ones() as usize != starts.len() {
                return false;
            }
            let subset: Vec<Vec2<Millimeters>> = (0..n)
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| templates[i])
                .collect();
            let template = PointSet::new(&subset).distances();
            let mut ratios: Vec<f64> = live
                .iter()
                .zip(template.iter())
                .filter(|(_, t)| t.as_f64() > 1.0)
                .map(|(l, t)| l.as_f64() / t.as_f64())
                .collect();
            let scale = if self.scale_invariant && !ratios.is_empty() {
                ratios.sort_by(f64::total_cmp);
                ratios[ratios.len() / 2]
            } else {
                1.0
            };
            if scale <= 0.0 {
                return false;
            }
            let tolerance = self.corridor.as_f64() * scale;
            live.iter()
                .zip(template.iter())
                .all(|(l, t)| (l.as_f64() - scale * t.as_f64()).abs() <= tolerance)
        })
    }

    /// Sorts the template strokes into canonical order -
    /// left-to-right, then top-to-bottom by each stroke's start
    /// point. Deterministic finger indices: finger (1) is the
    /// leftmost stroke, matching the badge/dot numbering the UI
    /// shows. Matching itself is order-free (k! assignment).
    pub fn sort_strokes(&mut self) {
        self.strokes.sort_by(|a, b| {
            let key = |stroke: &StrokePolyline| {
                stroke
                    .points
                    .first()
                    .map(|p| (p.x, p.y))
                    .unwrap_or_default()
            };
            key(a)
                .0
                .total_cmp(&key(b).0)
                .then_with(|| key(a).1.total_cmp(&key(b).1))
        });
    }
}

impl Spell {
    /// Loads a single spell `.toml` file - strokes are canonicalized
    /// (`sort_strokes`) so stored order is always left-to-right.
    pub fn load(path: &Path) -> std::io::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let mut spell: Self = toml::from_str(&content)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        spell.sort_strokes();
        Ok(spell)
    }

    /// Loads all `.toml` spell files from a directory, sorted by
    /// filename. Unreadable or invalid files are skipped and returned
    /// in the error list.
    pub fn load_dir(dir: &Path) -> (Vec<Self>, Vec<(PathBuf, std::io::Error)>) {
        let mut spells = Vec::new();
        let mut errors = Vec::new();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return (spells, errors);
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        files.sort();
        for file in files {
            match Self::load(&file) {
                Ok(spell) => spells.push(spell),
                Err(error) => errors.push((file, error)),
            }
        }
        (spells, errors)
    }

    /// Saves the spell as a TOML file (runtime-store persistence).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let content = toml::to_string_pretty(self)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        std::fs::write(path, content)
    }
}

/// Heap's algorithm - visits every permutation of `perm`, calling
/// `visit` on each (assignment problem is tiny; no Hungarian needed).
fn permute(perm: &mut Vec<usize>, k: usize, visit: &mut impl FnMut(&[usize])) {
    if k == perm.len() {
        visit(perm);
        return;
    }
    for i in k..perm.len() {
        perm.swap(k, i);
        permute(perm, k + 1, visit);
        perm.swap(k, i);
    }
}

#[cfg(test)]
mod tests {
    use super::Spell;
    use super::SpellArming;
    use super::SpellName;
    use crate::FingerCount;
    use crate::StrokePolyline;
    use smearor_commons_geometry::Millimeters;
    use smearor_commons_geometry::Vec2;

    fn v_shape() -> Spell {
        Spell {
            name: SpellName::new("V"),
            fingers: FingerCount::new(1),
            corridor: Millimeters::new(15.0),
            scale_invariant: true,
            enabled: true,
            strokes: vec![StrokePolyline::new(vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(30.0, 40.0),
                Vec2::new(60.0, 0.0),
            ])],
            arming: SpellArming::Free,
        }
    }

    #[test]
    fn matching_v_scores_under_corridor() {
        // Same V drawn shifted and 1.5x bigger.
        let traj = vec![
            Vec2::new(100.0, 100.0),
            Vec2::new(145.0, 160.0),
            Vec2::new(190.0, 100.0),
        ];
        let score = v_shape().try_match(&[traj]).unwrap();
        assert!(score.as_f64() < 15.0, "score {}", score.as_f64());
    }

    #[test]
    fn wrong_shape_scores_over_corridor() {
        let traj = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(30.0, 0.0),
            Vec2::new(60.0, 0.0),
        ];
        assert!(v_shape().try_match(&[traj]).unwrap().as_f64() > 15.0);
    }

    #[test]
    fn wrong_finger_count_rejects() {
        let traj = vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)];
        assert!(v_shape().try_match(&[traj.clone(), traj]).is_none());
    }

    #[test]
    fn disabled_spell_rejects() {
        let mut spell = v_shape();
        spell.enabled = false;
        let traj = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(30.0, 40.0),
            Vec2::new(60.0, 0.0),
        ];
        assert!(spell.try_match(&[traj]).is_none());
    }

    #[test]
    fn two_finger_spell_matches_independent_of_finger_order() {
        let mut spell = v_shape();
        spell.fingers = FingerCount::new(2);
        // Template starts mirror the live constellation - the
        // constellation gate checks start-point distances on top
        // of the shape score.
        spell.strokes = vec![
            StrokePolyline::new(vec![Vec2::new(0.0, 0.0), Vec2::new(50.0, 0.0)]),
            StrokePolyline::new(vec![Vec2::new(70.0, 10.0), Vec2::new(70.0, 60.0)]),
        ];
        // Finger order swapped vs template order - assignment must
        // find the right pairing.
        let horizontal = vec![Vec2::new(10.0, 10.0), Vec2::new(60.0, 10.0)];
        let vertical = vec![Vec2::new(80.0, 20.0), Vec2::new(80.0, 70.0)];
        let score = spell
            .try_match(&[vertical.clone(), horizontal.clone()])
            .unwrap();
        assert!(score.as_f64() < 5.0, "score {}", score.as_f64());
        let score2 = spell.try_match(&[horizontal, vertical]).unwrap();
        assert!(score2.as_f64() < 5.0);
    }

    #[test]
    fn live_viable_keeps_in_corridor_prefix() {
        // Half-drawn V at another position, 1.5x bigger - still
        // inside the corridor, so the spell stays viable.
        let partial = vec![Vec2::new(100.0, 100.0), Vec2::new(145.0, 160.0)];
        assert!(v_shape().live_viable(&[partial]));
    }

    #[test]
    fn live_viable_drops_off_corridor_stroke() {
        // Straight right-drag where the template wants a V - the
        // prefix check must evict the spell mid-episode.
        let wrong = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(30.0, 0.0),
            Vec2::new(60.0, 0.0),
        ];
        assert!(!v_shape().live_viable(&[wrong]));
    }

    #[test]
    fn live_viable_drops_surplus_fingers() {
        let traj = vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)];
        assert!(!v_shape().live_viable(&[traj.clone(), traj]));
    }

    /// Two-finger spell whose template starts sit ~71 mm apart -
    /// shared fixture for the constellation-gate tests.
    fn two_finger_shape() -> Spell {
        let mut spell = v_shape();
        spell.fingers = FingerCount::new(2);
        spell.strokes = vec![
            StrokePolyline::new(vec![Vec2::new(0.0, 0.0), Vec2::new(50.0, 0.0)]),
            StrokePolyline::new(vec![Vec2::new(70.0, 10.0), Vec2::new(70.0, 60.0)]),
        ];
        spell
    }

    #[test]
    fn spread_constellation_scores_but_misses() {
        // Same two shapes but the live fingers start ~290 mm
        // farther apart than the template's - the shape score
        // cannot see it, the constellation gate must reject.
        // (scale_invariant = false: for a two-point constellation a
        // scale fit would absorb ANY spread - the gate only bites
        // at fixed scale or with 3+ fingers.)
        let mut spell = two_finger_shape();
        spell.scale_invariant = false;
        let horizontal = vec![Vec2::new(10.0, 10.0), Vec2::new(60.0, 10.0)];
        let vertical = vec![Vec2::new(300.0, 20.0), Vec2::new(300.0, 70.0)];
        let diag = spell.diagnostics(&[horizontal, vertical]).unwrap();
        assert!(!diag.constellation_ok);
        assert!(!diag.matched);
    }

    #[test]
    fn inconsistent_constellation_misses_under_scale_invariance() {
        // Three fingers collinear where the template wants a
        // triangle - no single scale fits all three distances, so
        // the gate rejects even for a scale_invariant spell.
        let mut spell = two_finger_shape();
        spell.fingers = FingerCount::new(3);
        spell.strokes.push(StrokePolyline::new(vec![
            Vec2::new(30.0, 60.0),
            Vec2::new(60.0, 80.0),
        ]));
        let horizontal = vec![Vec2::new(10.0, 10.0), Vec2::new(60.0, 10.0)];
        let vertical = vec![Vec2::new(80.0, 20.0), Vec2::new(80.0, 70.0)];
        let extra = vec![Vec2::new(150.0, 10.0), Vec2::new(180.0, 30.0)];
        let diag = spell.diagnostics(&[horizontal, vertical, extra]).unwrap();
        assert!(!diag.constellation_ok);
        assert!(!diag.matched);
    }

    #[test]
    fn fitting_constellation_keeps_match() {
        // Same constellation as the template (shifted only) -
        // shape and arrangement both fit.
        let horizontal = vec![Vec2::new(10.0, 10.0), Vec2::new(60.0, 10.0)];
        let vertical = vec![Vec2::new(80.0, 20.0), Vec2::new(80.0, 70.0)];
        let diag = two_finger_shape()
            .diagnostics(&[horizontal, vertical])
            .unwrap();
        assert!(diag.constellation_ok);
        assert!(diag.matched);
    }

    #[test]
    fn scaled_constellation_stays_viable() {
        // Live constellation is the template's at 2x - the
        // scale_invariant fit must keep the spell in the race.
        let horizontal = vec![Vec2::new(10.0, 10.0), Vec2::new(110.0, 10.0)];
        let vertical = vec![Vec2::new(150.0, 30.0), Vec2::new(150.0, 130.0)];
        assert!(two_finger_shape().live_viable(&[horizontal, vertical]));
    }

    #[test]
    fn live_viable_drops_implausible_hands() {
        // Three fingers each > HAND_SPAN apart - no two hands can
        // cover that, so the spell drops out regardless of shape.
        let mut spell = two_finger_shape();
        spell.fingers = FingerCount::new(3);
        spell.strokes.push(StrokePolyline::new(vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(30.0, 30.0),
        ]));
        let trajs = vec![
            vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)],
            vec![Vec2::new(400.0, 0.0), Vec2::new(410.0, 0.0)],
            vec![Vec2::new(800.0, 0.0), Vec2::new(810.0, 0.0)],
        ];
        assert!(!spell.live_viable(&trajs));
    }

    /// Circle template with a deliberately wide corridor like a
    /// loosely trained spell - the retrace check, not the corridor,
    /// must be what evicts backtracking strokes.
    fn circle_shape() -> Spell {
        let mut spell = v_shape();
        spell.corridor = Millimeters::new(44.0);
        spell.strokes = vec![StrokePolyline::new(
            (0..=12)
                .map(|i| {
                    let a = i as f64 / 12.0 * 2.0 * std::f64::consts::PI;
                    Vec2::new(30.0 + 30.0 * a.cos(), 30.0 + 30.0 * a.sin())
                })
                .collect(),
        )];
        spell
    }

    #[test]
    fn live_viable_drops_retracing_stroke() {
        // Half the circle forward, then back along the same arc to
        // the origin (a crescent) - the template walk can wait, so
        // the pure prefix distance still fits inside the wide
        // corridor; the retrace ratio must be what evicts it.
        let mut crescent: Vec<Vec2<Millimeters>> = (0..=6)
            .map(|i| {
                let a = i as f64 / 12.0 * 2.0 * std::f64::consts::PI;
                Vec2::new(30.0 + 30.0 * a.cos(), 30.0 + 30.0 * a.sin())
            })
            .collect();
        crescent.extend(crescent.iter().rev().skip(1).cloned().collect::<Vec<_>>());
        assert!(!circle_shape().live_viable(&[crescent]));
    }

    #[test]
    fn live_viable_keeps_closing_circle() {
        // Nearly complete circle - the end legitimately returns
        // near the start; the template's own path does the same.
        let circle: Vec<Vec2<Millimeters>> = (0..=11)
            .map(|i| {
                let a = i as f64 / 12.0 * 2.0 * std::f64::consts::PI;
                Vec2::new(30.0 + 30.0 * a.cos(), 30.0 + 30.0 * a.sin())
            })
            .collect();
        assert!(circle_shape().live_viable(&[circle]));
    }
}
