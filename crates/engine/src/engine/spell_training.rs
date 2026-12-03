//! Spell training state - collects completed gesture episodes and
//! derives the template plus a corridor suggestion (SPELLS.md's
//! learn-by-repetition).

use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Vec2;
use tangible_objects_model::FingerCount;
use tangible_objects_model::Spell;
use tangible_objects_model::SpellArming;
use tangible_objects_model::SpellName;
use tangible_objects_model::StrokePolyline;

/// Repetitions a spell training captures before it derives template
/// and corridor - learn-by-repetition like the tangible training
/// (SPELLS.md).
pub const SPELL_TRAINING_REPETITIONS: usize = 3;

/// Floor under a suggested corridor - training jitter alone never
/// produces a corridor tighter than this.
const MIN_TRAINED_CORRIDOR: Millimeters = Millimeters::new(5.0);

/// Margin over the worst repetition-vs-template score - the
/// suggestion should accept the next close-enough repetition, not
/// only the exact three it learned from.
const CORRIDOR_MARGIN: f64 = 1.3;

/// An in-progress spell training session (SPELLS.md). Completed
/// gesture episodes are captured until `repetitions` land; the
/// first episode becomes the template and the corridor is derived
/// from the repetitions' worst deviation from it.
pub(crate) struct SpellTraining {
    /// Name of the spell being trained.
    name: SpellName,
    /// Arming the finished spell carries - the trainer does not gate
    /// episodes on it (every completed episode counts).
    arming: SpellArming,
    /// Repetitions to capture before the spell is derived - the
    /// `TrainSpell` command's count or the default.
    repetitions: usize,
    /// Captured episodes, each a per-finger stroke list. Only
    /// episodes matching the first episode's stroke count count - a
    /// mistimed repetition doesn't corrupt the template.
    episodes: Vec<Vec<Vec<Vec2<Millimeters>>>>,
}

impl SpellTraining {
    /// Arms a training session for `name`; `arming` becomes the
    /// finished spell's trigger, `repetitions` overrides the
    /// default [`SPELL_TRAINING_REPETITIONS`] run count.
    pub(crate) fn new(name: SpellName, arming: SpellArming, repetitions: usize) -> Self {
        Self {
            name,
            arming,
            repetitions: repetitions.max(1),
            episodes: Vec::new(),
        }
    }

    /// Repetitions captured so far - the GUI training card's
    /// progress display.
    pub(crate) fn captured(&self) -> usize {
        self.episodes.len()
    }

    /// Repetitions the session needs - the progress display's
    /// denominator.
    pub(crate) fn target(&self) -> usize {
        self.repetitions
    }

    /// Captures one completed episode - the per-finger stroke
    /// polylines in surface millimeters. Returns the finished
    /// [`Spell`] once `repetitions` consistent episodes landed;
    /// mismatched finger counts are skipped so the user can retry a
    /// flubbed repetition without restarting.
    pub(crate) fn capture(&mut self, strokes: Vec<Vec<Vec2<Millimeters>>>) -> Option<Spell> {
        if strokes.is_empty()
            || self
                .episodes
                .first()
                .is_some_and(|first| first.len() != strokes.len())
        {
            return None;
        }
        self.episodes.push(strokes);
        if self.episodes.len() < self.repetitions {
            return None;
        }
        Some(self.finish())
    }

    /// Template = first episode; corridor = worst
    /// repetition-vs-template match score scaled by
    /// `CORRIDOR_MARGIN` and floored - the same normalized-Fréchet
    /// metric `try_match` will apply at runtime.
    fn finish(&self) -> Spell {
        let template = &self.episodes[0];
        let mut probe = Spell {
            name: self.name.clone(),
            fingers: FingerCount::new(template.len()),
            corridor: Millimeters::new(f64::INFINITY),
            scale_invariant: true,
            enabled: true,
            strokes: template
                .iter()
                .map(|points| StrokePolyline::new(points.clone()))
                .collect(),
            arming: self.arming.clone(),
        };
        // Canonical stroke order - finger (1) is the leftmost start
        // in every UI (badge, dots, diagnostics).
        probe.sort_strokes();
        let worst = self.episodes[1..]
            .iter()
            .filter_map(|episode| probe.try_match(episode))
            .fold(Millimeters::ZERO, Millimeters::max);
        Spell {
            corridor: (worst * CORRIDOR_MARGIN).max(MIN_TRAINED_CORRIDOR),
            ..probe
        }
    }
}
