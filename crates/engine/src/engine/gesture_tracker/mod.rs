//! `GestureTracker` - accumulates per-slot trajectories and
//! dispatches completed strokes against registered spells
//! (SPELLS.md's recognition core).
//!
//! Arming (SPELLS.md phase model): a spell only matches when its
//! declared arming condition was satisfied for the episode:
//!
//! - `free` - always armed (legacy/freeform gestures).
//! - `exclusive-zone` - every stroke point must stay inside the
//!   zone's region.
//! - `start-spot` - the episode's first contact must land inside
//!   the spot's region.
//! - `five-finger-tap` - a short simultaneous five-contact tap
//!   latches arming for a window; the next episode may draw with
//!   fewer fingers.
//! - `tangible-chord` - a tracked tangible of the named pattern
//!   acts as the wand; its center path is the stroke and lifting
//!   the tangible completes the spell.

use std::collections::HashMap;
use std::collections::HashSet;
use std::time::Duration;
use std::time::Instant;

use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Vec2;
use tangible_objects_model::FieldSet;
use tangible_objects_model::HandName;
use tangible_objects_model::HandProfile;
use tangible_objects_model::PatternName;
use tangible_objects_model::PointSet;
use tangible_objects_model::SlotSet;
use tangible_objects_model::Spell;
use tangible_objects_model::SpellArming;
use tangible_objects_model::SpellCandidate;
use tangible_objects_model::SpellDiagnostics;
use tangible_objects_model::SpellMatched;
use tangible_objects_model::SpellName;
use tangible_objects_model::TangibleId;
use tangible_objects_model::TouchPoint;
use tangible_objects_model::TouchPointSlot;
use tangible_objects_model::TrackedTangible;

mod episode;
mod pending_tap;

use super::Trajectory;
use crate::engine::spell_training::SPELL_TRAINING_REPETITIONS;
use crate::engine::spell_training::SpellTraining;
use episode::Episode;
use pending_tap::PendingTap;

/// Minimum stroke path length for a slot to count as a gesture
/// candidate - below it a contact is a rest or a normal touch
/// (SPELLS.md's temporal discriminator).
const MIN_STROKE_PATH: Millimeters = Millimeters::new(20.0);

/// Minimum distance between appended trajectory samples -
/// dedupes the position stream so the polyline stays sparse.
const SAMPLE_STEP: Millimeters = Millimeters::new(2.0);

/// Maximum spread between the five contacts' down events for a
/// five-finger tap to count as simultaneous (SPELLS.md).
const TAP_SPREAD: Duration = Duration::from_millis(150);

/// Maximum total duration of a five-finger tap (down to last lift).
const TAP_TOTAL: Duration = Duration::from_millis(400);

/// How long a completed five-finger tap keeps the arming latch.
const TAP_LATCH: Duration = Duration::from_secs(10);

/// Number of simultaneous contacts forming a five-finger tap.
const TAP_CONTACTS: usize = 5;

/// Window each expected finger must land within, measured from the
/// most recent finger-down of the episode. Fingers of a deliberate
/// multi-finger gesture land nearly simultaneously (or in quick
/// succession across two hands); a spell still missing fingers
/// after the window can no longer complete and drops out of the
/// live candidacy - "still in the race" means "still completable".
const FINGER_ARRIVAL_WINDOW: Duration = Duration::from_millis(500);

/// Accumulates per-slot stroke trajectories and recognizes spells
/// once a gesture episode completes.
///
/// An episode spans from the first contact until every gesture slot
/// has lifted (`Dispatch` in SPELLS.md's phase model). The tracker
/// evaluates each spell's [`SpellArming`] against the episode's
/// facts - unsatisfied arming excludes the spell from matching.
#[derive(Default)]
pub struct GestureTracker {
    /// Registered spells to match completed strokes against.
    spells: Vec<Spell>,
    /// Registered handprints - `five-finger-tap` spells naming a
    /// `hand` only arm when the tap's constellation matched that
    /// profile (per-user spells, SPELLS.md).
    hands: Vec<HandProfile>,
    /// Live stroke per slot - exists while the contact is down.
    trajectories: HashMap<TouchPointSlot, Trajectory>,
    /// Strokes completed during the current episode (slot lifted
    /// while others still move), keyed by their slot so a matched
    /// spell can name the contacts it consumed.
    completed: Vec<(TouchPointSlot, Vec<Vec2<Millimeters>>)>,
    /// The episode's first contact point - `start-spot` arming.
    episode_first: Option<Vec2<Millimeters>>,
    /// Down timestamp per live slot - five-finger-tap detection.
    down_at: HashMap<TouchPointSlot, Instant>,
    /// Most recent finger-down of the episode - the rolling anchor
    /// of [`FINGER_ARRIVAL_WINDOW`]. Multi-finger gestures land
    /// sequentially, so the deadline rolls with each new contact.
    last_finger_down: Option<Instant>,
    /// Candidate tap: the simultaneous contact group waiting for a
    /// full lift within [`TAP_TOTAL`].
    pending_tap: Option<PendingTap>,
    /// `five-finger-tap` latch deadline - armed while in the future.
    five_tap_armed_until: Option<Instant>,
    /// The hand the latched tap matched - `None` while unlatched or
    /// when no registered handprint matched (unidentified hands
    /// still arm `hand: None` spells).
    armed_hand: Option<HandName>,
    /// Slots consumed by the last dispatched spell - the boundary
    /// drops their withheld events instead of replaying them.
    consumed: SlotSet,
    /// Active spell-training session - episodes are captured as
    /// template repetitions instead of matched (SPELLS.md).
    training: Option<SpellTraining>,
    /// The spell the last training session derived - the device loop
    /// picks it up and registers it persistently.
    trained: Option<Spell>,
    /// Center trajectory per wand tangible, keyed by tangible ID -
    /// only tangibles whose pattern backs a `tangible-chord` spell.
    chords: HashMap<TangibleId, (PatternName, Trajectory)>,
    /// Slots whose first contact landed inside an enabled field -
    /// SPELLS.md's field exclusion: such strokes are never gesture
    /// candidates, so they join neither trajectories, episodes nor
    /// five-finger taps. The block holds for the contact's lifetime
    /// even when it later leaves the field.
    field_blocked: HashSet<TouchPointSlot>,
    /// Best candidate's match evaluation of the last dispatched
    /// episode - SPELLS.md's debug view (per-stroke Fréchet vs
    /// corridor plus the finger assignment), retained for near
    /// misses too.
    diagnostics: Option<SpellDiagnostics>,
    /// Spells eliminated from the live candidacy of the current
    /// episode. `live_viable` re-normalizes the partial stroke
    /// every frame, so a borderline spell can flicker in and out -
    /// once it fails the corridor it stays out until the episode
    /// ends (the candidacy readout is strictly monotonic).
    eliminated: HashSet<SpellName>,
}

impl GestureTracker {
    /// An empty tracker - no spells registered yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the spell set (load/reload path).
    pub fn set_spells(&mut self, spells: Vec<Spell>) {
        self.spells = spells;
    }

    /// Registers a spell at runtime (`Register`).
    pub fn add_spell(&mut self, spell: Spell) {
        self.spells.retain(|s| s.name != spell.name);
        self.spells.push(spell);
    }

    /// Unregisters a spell by name - `false` when unknown.
    pub fn remove_spell(&mut self, name: &SpellName) -> bool {
        let before = self.spells.len();
        self.spells.retain(|s| &s.name != name);
        self.spells.len() != before
    }

    /// Flips a spell's `enabled` flag - `false` when unknown.
    pub fn set_spell_enabled(&mut self, name: &SpellName, enabled: bool) -> bool {
        match self.spells.iter_mut().find(|s| &s.name == name) {
            Some(spell) => {
                spell.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// Sets a spell's match corridor (`SetSpellCorridor` command) -
    /// `false` when unknown. Session-scoped like `enabled`: the
    /// store file keeps its value until `PersistSpells` runs.
    pub fn set_spell_corridor(&mut self, name: &SpellName, corridor: Millimeters) -> bool {
        match self.spells.iter_mut().find(|s| &s.name == name) {
            Some(spell) => {
                spell.corridor = corridor;
                true
            }
            None => false,
        }
    }

    /// The registered spells.
    pub fn spells(&self) -> &[Spell] {
        &self.spells
    }

    /// Replaces the handprint set (`hands.d` load path).
    pub fn set_hands(&mut self, hands: Vec<HandProfile>) {
        self.hands = hands;
    }

    /// Registers a handprint at runtime
    /// (`Registration::HandProfile`).
    pub fn add_hand(&mut self, hand: HandProfile) {
        self.hands.retain(|h| h.name != hand.name);
        self.hands.push(hand);
    }

    /// Unregisters a handprint by name - `false` when unknown.
    pub fn remove_hand(&mut self, name: &HandName) -> bool {
        let before = self.hands.len();
        self.hands.retain(|h| &h.name != name);
        self.hands.len() != before
    }

    /// The registered handprints.
    pub fn hands(&self) -> &[HandProfile] {
        &self.hands
    }

    /// Live trajectories for the debug overlay.
    pub fn trajectories(&self) -> &HashMap<TouchPointSlot, Trajectory> {
        &self.trajectories
    }

    /// Slots to withhold from forwarding while their episode is
    /// armed (SPELLS.md's state-gated suppression). Only an armed
    /// episode suppresses - an unarmed stroke (a normal drag,
    /// pinch or scroll) must flow through untouched, so arming is
    /// evaluated on the live trajectories, not on dispatch.
    pub fn gesture_slots(&self, now: Instant) -> SlotSet {
        if !self.armed_episode_active(now) {
            return SlotSet::default();
        }
        self.trajectories.keys().copied().collect()
    }

    /// Slots consumed by a dispatched spell - their withheld events
    /// must drop permanently, never replay (a matched stroke is the
    /// input itself, not deferred desktop input).
    pub fn take_consumed(&mut self) -> SlotSet {
        std::mem::take(&mut self.consumed)
    }

    /// Whether any registered spell's arming is satisfied by the
    /// in-progress episode - the live counterpart of
    /// [`GestureTracker::episode_armed`] used for suppression.
    ///
    /// `free` and `tangible-chord` never arm a touch episode:
    /// freeform strokes flow through (SPELLS.md's defer-and-replay
    /// caveat) and chord slots are already suppressed via their
    /// tangible binding.
    fn armed_episode_active(&self, now: Instant) -> bool {
        self.spells.iter().any(|spell| match &spell.arming {
            SpellArming::Free | SpellArming::TangibleChord { .. } => false,
            SpellArming::ExclusiveZone { region } => self
                .trajectories
                .values()
                .all(|traj| traj.points.iter().all(|point| region.contains(point))),
            SpellArming::StartSpot { region } => self
                .episode_first
                .is_some_and(|point| region.contains(&point)),
            SpellArming::FiveFingerTap { hand } => {
                self.five_tap_armed(now) && self.hand_satisfied(hand)
            }
        })
    }

    /// Spells still "in the race" of the in-progress episode -
    /// enabled, live-armed, able to reach their finger count and
    /// still inside the corridor as a stroke prefix
    /// (`Spell::live_viable`; the overlay's candidate readout.
    /// Matching itself stays post-hoc, a candidate carries no
    /// score yet). A spell that fails the corridor check is latched
    /// into `eliminated` so the candidacy shrinks monotonically -
    /// partial-stroke renormalization would otherwise let
    /// borderline spells flicker in and out.
    pub fn live_candidates(&mut self, now: Instant) -> Vec<SpellCandidate> {
        if self.trajectories.is_empty() && self.completed.is_empty() {
            self.eliminated.clear();
            self.last_finger_down = None;
            return Vec::new();
        }
        // A spell still missing fingers after the arrival window
        // cannot complete - the deadline rolls with each new
        // finger-down, so sequential landings stay candidatable.
        let deadline_expired = self
            .last_finger_down
            .is_some_and(|at| now.duration_since(at) > FINGER_ARRIVAL_WINDOW);
        let strokes: Vec<Vec<Vec2<Millimeters>>> = self
            .completed
            .iter()
            .map(|(_, points)| points.clone())
            .chain(self.trajectories.values().map(|traj| traj.points.clone()))
            .collect();
        let candidates: Vec<SpellCandidate> = self
            .spells
            .iter()
            .filter(|spell| spell.enabled)
            .filter(|spell| spell.fingers.as_usize() >= strokes.len())
            .filter(|spell| self.live_armed(spell, now))
            .filter(|spell| !self.eliminated.contains(&spell.name))
            .filter(|spell| !(spell.fingers.as_usize() > strokes.len() && deadline_expired))
            .filter(|spell| spell.live_viable(&strokes))
            .map(|spell| SpellCandidate {
                name: spell.name.clone(),
                corridor: spell.corridor,
            })
            .collect();
        let failed: Vec<SpellName> = self
            .spells
            .iter()
            .filter(|spell| spell.enabled && !self.eliminated.contains(&spell.name))
            .filter(|spell| {
                spell.fingers.as_usize() >= strokes.len()
                    && self.live_armed(spell, now)
                    && ((spell.fingers.as_usize() > strokes.len() && deadline_expired)
                        || !spell.live_viable(&strokes))
            })
            .map(|spell| spell.name.clone())
            .collect();
        self.eliminated.extend(failed);
        candidates
    }

    /// Per-spell arming against the live episode's facts - the
    /// [`GestureTracker::episode_armed`] counterpart evaluated on
    /// in-progress strokes (unlike `armed_episode_active`, `free`
    /// spells count as armed: they still match at dispatch).
    fn live_armed(&self, spell: &Spell, now: Instant) -> bool {
        match &spell.arming {
            SpellArming::Free => true,
            SpellArming::ExclusiveZone { region } => {
                self.trajectories
                    .values()
                    .all(|traj| traj.points.iter().all(|point| region.contains(point)))
                    && self
                        .completed
                        .iter()
                        .all(|(_, points)| points.iter().all(|point| region.contains(point)))
            }
            SpellArming::StartSpot { region } => self
                .episode_first
                .is_some_and(|point| region.contains(&point)),
            SpellArming::FiveFingerTap { hand } => {
                self.five_tap_armed(now) && self.hand_satisfied(hand)
            }
            SpellArming::TangibleChord { .. } => false,
        }
    }

    /// Whether the latched tap's identified hand satisfies a spell's
    /// `hand` binding - `None` accepts any tap (identified or not).
    fn hand_satisfied(&self, required: &Option<HandName>) -> bool {
        required
            .as_ref()
            .is_none_or(|required| self.armed_hand.as_ref() == Some(required))
    }

    /// Feeds one frame's contacts and tracked tangibles: records
    /// five-finger taps, accumulates wand trajectories, appends
    /// positions for live slots, completes lifted slots, and
    /// dispatches when an episode closes (all gesture contacts or
    /// the wand lifted). `now` is injected for testability;
    /// `field_sets` carries the registered fields so a stroke
    /// starting inside an enabled one is never a gesture candidate
    /// (SPELLS.md's field exclusion).
    pub fn observe_frame(
        &mut self,
        touches: &[TouchPoint],
        tracked: &[TrackedTangible],
        now: Instant,
        field_sets: &[FieldSet],
    ) -> Option<SpellMatched> {
        let live: HashSet<TouchPointSlot> = touches.iter().map(|t| t.slot).collect();
        self.field_blocked.retain(|slot| live.contains(slot));
        for touch in touches {
            if !self.trajectories.contains_key(&touch.slot)
                && !self.field_blocked.contains(&touch.slot)
                && field_sets
                    .iter()
                    .any(|set| set.enabled && set.contains_point(&touch.pos))
            {
                self.field_blocked.insert(touch.slot);
            }
        }
        let eligible: Vec<TouchPoint> = touches
            .iter()
            .filter(|touch| !self.field_blocked.contains(&touch.slot))
            .cloned()
            .collect();

        self.track_five_tap(&eligible, now);
        let chord_match = self.track_chords(tracked);

        let lifted: Vec<TouchPointSlot> = self
            .trajectories
            .keys()
            .copied()
            .filter(|slot| !live.contains(slot))
            .collect();
        for slot in lifted {
            if let Some(traj) = self.trajectories.remove(&slot)
                && traj.path_length >= MIN_STROKE_PATH
            {
                self.completed.push((slot, traj.points));
            }
        }

        for touch in &eligible {
            if !self.trajectories.contains_key(&touch.slot) {
                self.last_finger_down = Some(now);
            }
            let traj = self.trajectories.entry(touch.slot).or_default();
            let Some(last) = traj.points.last() else {
                traj.points.push(touch.pos);
                continue;
            };
            let step = last.distance(&touch.pos);
            if step >= SAMPLE_STEP {
                traj.path_length = traj.path_length + step;
                traj.points.push(touch.pos);
            }
        }
        if self.episode_first.is_none() {
            self.episode_first = eligible.first().map(|t| t.pos);
        }

        // Dispatch: the touch episode closes when every gesture slot
        // has lifted. A chord dispatch wins over a same-frame touch
        // dispatch - wand strokes are unambiguous by construction.
        if let Some(matched) = chord_match {
            return Some(matched);
        }
        if self.trajectories.is_empty() {
            let first_point = self.episode_first.take();
            if self.completed.is_empty() {
                return None;
            }
            let strokes = std::mem::take(&mut self.completed);
            let episode = Episode {
                strokes: &strokes,
                first_point,
                five_tap_armed: self.five_tap_armed(now),
                armed_hand: self.armed_hand.clone(),
            };
            if episode.five_tap_armed {
                self.five_tap_armed_until = None;
                self.armed_hand = None;
            }
            // A training session consumes the episode instead of
            // matching it - the strokes become template repetitions
            // (SPELLS.md's learn-by-repetition).
            if self.training.is_some() {
                self.capture_training(episode.polylines());
                return None;
            }
            return self.dispatch(&episode);
        }
        None
    }

    /// Feeds a completed episode into the training buffer; a full
    /// session moves the finished spell into `trained` and disarms.
    fn capture_training(&mut self, strokes: Vec<Vec<Vec2<Millimeters>>>) {
        if let Some(training) = self.training.as_mut()
            && let Some(spell) = training.capture(strokes)
        {
            self.trained = Some(spell);
            self.training = None;
        }
    }

    /// Arms spell training (`TrainSpell` command): episodes are
    /// captured as template repetitions instead of matched until
    /// `repetitions` consistent ones land (`None` → the default
    /// [`SPELL_TRAINING_REPETITIONS`]).
    pub fn start_training(
        &mut self,
        name: SpellName,
        arming: SpellArming,
        repetitions: Option<usize>,
    ) {
        self.training = Some(SpellTraining::new(
            name,
            arming,
            repetitions.unwrap_or(SPELL_TRAINING_REPETITIONS),
        ));
    }

    /// Whether a training session is currently capturing.
    pub fn is_training(&self) -> bool {
        self.training.is_some()
    }

    /// Repetitions the active training session captured and its
    /// target - `None` while no `TrainSpell` session is armed.
    pub fn training_progress(&self) -> Option<(usize, usize)> {
        self.training
            .as_ref()
            .map(|training| (training.captured(), training.target()))
    }

    /// Match evaluation of the last dispatched episode - the best
    /// candidate's per-stroke scores and corridor verdict
    /// (SPELLS.md's debug view). `None` until an episode evaluated
    /// at least one armed spell.
    pub fn spell_diagnostics(&self) -> Option<&SpellDiagnostics> {
        self.diagnostics.as_ref()
    }

    /// The finished trained spell, once - `None` until the
    /// repetition count landed.
    pub fn take_trained_spell(&mut self) -> Option<Spell> {
        self.trained.take()
    }

    /// `true` while the five-finger-tap latch is held.
    fn five_tap_armed(&self, now: Instant) -> bool {
        self.five_tap_armed_until
            .is_some_and(|deadline| now < deadline)
    }

    /// Five-finger tap detection: five contacts down within
    /// [`TAP_SPREAD`] and fully lifted within [`TAP_TOTAL`] latches
    /// arming for [`TAP_LATCH`].
    fn track_five_tap(&mut self, touches: &[TouchPoint], now: Instant) {
        let live: HashSet<TouchPointSlot> = touches.iter().map(|t| t.slot).collect();
        self.down_at.retain(|slot, _| live.contains(slot));
        for touch in touches {
            self.down_at.entry(touch.slot).or_insert(now);
        }

        if let Some(tap) = &self.pending_tap {
            let all_lifted = tap
                .contacts
                .iter()
                .all(|contact| !live.contains(&contact.slot));
            let expired = now.duration_since(tap.started) > TAP_TOTAL;
            if all_lifted || expired {
                if all_lifted && !expired {
                    // The tap's constellation identifies the hand -
                    // per-user `five-finger-tap` spells only arm for
                    // the handprint it matched.
                    let points: Vec<Vec2<Millimeters>> =
                        tap.contacts.iter().map(|contact| contact.pos).collect();
                    self.armed_hand = self
                        .hands
                        .iter()
                        .find(|hand| hand.matches(PointSet::new(&points)))
                        .map(|hand| hand.name.clone());
                    self.five_tap_armed_until = Some(now + TAP_LATCH);
                }
                self.pending_tap = None;
            }
            return;
        }

        // A fresh simultaneous five-contact cluster arms a pending tap.
        let mut recent: Vec<(Instant, TouchPointSlot)> = self
            .down_at
            .iter()
            .filter(|(_, at)| now.duration_since(**at) <= TAP_SPREAD)
            .map(|(slot, at)| (*at, *slot))
            .collect();
        if recent.len() >= TAP_CONTACTS {
            recent.sort_by_key(|(at, _)| *at);
            let earliest = recent.first().map(|(at, _)| *at).unwrap_or(now);
            let contacts: Vec<TouchPoint> = recent
                .iter()
                .take(TAP_CONTACTS)
                .filter_map(|(_, slot)| touches.iter().find(|touch| touch.slot == *slot).cloned())
                .collect();
            self.pending_tap = Some(PendingTap {
                started: earliest,
                contacts,
            });
        }
    }

    /// Wand trajectories for `tangible-chord` spells: the center
    /// path of every tracked tangible whose pattern backs a chord
    /// spell. A disappearing tangible completes its spell episode.
    fn track_chords(&mut self, tracked: &[TrackedTangible]) -> Option<SpellMatched> {
        let live_ids: HashSet<TangibleId> = tracked.iter().map(|t| t.id).collect();
        let lifted: Vec<TangibleId> = self
            .chords
            .keys()
            .copied()
            .filter(|id| !live_ids.contains(id))
            .collect();
        let mut matched = None;
        for id in lifted {
            if let Some((pattern, traj)) = self.chords.remove(&id)
                && traj.path_length >= MIN_STROKE_PATH
            {
                matched = self.dispatch_chord(&pattern, &traj.points).or(matched);
            }
        }

        // A tangible acts as wand when at least one chord spell
        // names its pattern - or accepts any tangible (`None`).
        let wand_for = |pattern: &PatternName| {
            self.spells.iter().any(|s| match &s.arming {
                SpellArming::TangibleChord { pattern: p } => {
                    p.as_ref().is_none_or(|p| p == pattern)
                }
                _ => false,
            })
        };
        for tangible in tracked {
            if !wand_for(&tangible.pattern_name) {
                continue;
            }
            let traj = &mut self
                .chords
                .entry(tangible.id)
                .or_insert_with(|| (tangible.pattern_name.clone(), Trajectory::default()))
                .1;
            let Some(last) = traj.points.last() else {
                traj.points.push(tangible.center);
                continue;
            };
            let step = last.distance(&tangible.center);
            if step >= SAMPLE_STEP {
                traj.path_length = traj.path_length + step;
                traj.points.push(tangible.center);
            }
        }
        matched
    }

    /// Whether the episode satisfied a spell's arming condition -
    /// `tangible-chord` never matches touch episodes (it dispatches
    /// via [`GestureTracker::dispatch_chord`]).
    fn episode_armed(&self, spell: &Spell, episode: &Episode<'_>) -> bool {
        match &spell.arming {
            SpellArming::Free => true,
            SpellArming::ExclusiveZone { region } => episode.all_points_inside(region),
            SpellArming::StartSpot { region } => episode
                .first_point
                .is_some_and(|point| region.contains(&point)),
            SpellArming::FiveFingerTap { hand } => {
                episode.five_tap_armed
                    && hand
                        .as_ref()
                        .is_none_or(|required| episode.armed_hand.as_ref() == Some(required))
            }
            SpellArming::TangibleChord { .. } => false,
        }
    }

    /// Evaluates the completed stroke set against all spells whose
    /// arming the episode satisfied; the lowest score wins when it
    /// sits inside the spell's corridor. A match marks the episode's
    /// slots consumed - the boundary drops their withheld events
    /// instead of replaying the stroke.
    fn dispatch(&mut self, episode: &Episode<'_>) -> Option<SpellMatched> {
        let polylines = episode.polylines();
        let mut best: Option<(&Spell, Millimeters)> = None;
        // The debug view keeps the closest candidate's diagnostics -
        // a miss still reports how far each stroke was off.
        let mut closest: Option<SpellDiagnostics> = None;
        for spell in &self.spells {
            if !self.episode_armed(spell, episode) {
                continue;
            }
            let Some(diag) = spell.diagnostics(&polylines) else {
                continue;
            };
            if diag.matched && best.is_none_or(|(_, best_score)| diag.score < best_score) {
                best = Some((spell, diag.score));
            }
            if closest
                .as_ref()
                .is_none_or(|current| diag.score < current.score)
            {
                closest = Some(diag);
            }
        }
        self.diagnostics = closest;
        let (spell, score) = best?;
        self.consumed = episode.strokes.iter().map(|(slot, _)| *slot).collect();
        Some(SpellMatched {
            name: spell.name.clone(),
            center: Trajectory::centroid(&polylines),
            score,
        })
    }

    /// Wand dispatch: the lifted tangible's center path is the sole
    /// stroke, matched against every `tangible-chord` spell naming
    /// the tangible's pattern.
    fn dispatch_chord(
        &mut self,
        pattern: &PatternName,
        points: &[Vec2<Millimeters>],
    ) -> Option<SpellMatched> {
        let strokes = [points.to_vec()];
        let mut best: Option<(&Spell, Millimeters)> = None;
        let mut closest: Option<SpellDiagnostics> = None;
        for spell in &self.spells {
            let armed = match &spell.arming {
                SpellArming::TangibleChord { pattern: p } => {
                    p.as_ref().is_none_or(|p| p == pattern)
                }
                _ => false,
            };
            if !armed {
                continue;
            }
            let Some(diag) = spell.diagnostics(&strokes) else {
                continue;
            };
            if diag.matched && best.is_none_or(|(_, best_score)| diag.score < best_score) {
                best = Some((spell, diag.score));
            }
            if closest
                .as_ref()
                .is_none_or(|current| diag.score < current.score)
            {
                closest = Some(diag);
            }
        }
        self.diagnostics = closest;
        let (spell, score) = best?;
        Some(SpellMatched {
            name: spell.name.clone(),
            center: Trajectory::centroid(&strokes),
            score,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::GestureTracker;
    use smearor_commons_geometry::Millimeters;
    use smearor_commons_geometry::RotationRad;
    use smearor_commons_geometry::Vec2;
    use std::time::Duration;
    use std::time::Instant;
    use tangible_objects_model::FieldPolicy;
    use tangible_objects_model::FingerCount;
    use tangible_objects_model::FrameCount;
    use tangible_objects_model::HandName;
    use tangible_objects_model::HandProfile;
    use tangible_objects_model::PatternId;
    use tangible_objects_model::PatternName;
    use tangible_objects_model::PinPositions;
    use tangible_objects_model::Region;
    use tangible_objects_model::Spell;
    use tangible_objects_model::SpellArming;
    use tangible_objects_model::SpellMatched;
    use tangible_objects_model::SpellName;
    use tangible_objects_model::StrokePolyline;
    use tangible_objects_model::TangibleId;
    use tangible_objects_model::TouchPoint;
    use tangible_objects_model::TrackedTangible;

    fn touch(slot: u32, x: f64, y: f64) -> TouchPoint {
        TouchPoint {
            slot: slot.into(),
            tracking_id: (slot as i32 + 1).into(),
            pos: Vec2::new(x, y),
        }
    }

    fn v_spell(arming: SpellArming) -> Spell {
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
            arming,
        }
    }

    /// Draws the V gesture at `offset`: down-stroke then up-stroke
    /// over successive frames.
    fn draw_v(
        tracker: &mut GestureTracker,
        offset: (f64, f64),
        now: Instant,
    ) -> Option<SpellMatched> {
        draw_v_in_fields(tracker, offset, now, &[])
    }

    /// [`draw_v`] variant carrying the registered field sets.
    fn draw_v_in_fields(
        tracker: &mut GestureTracker,
        offset: (f64, f64),
        now: Instant,
        field_sets: &[tangible_objects_model::FieldSet],
    ) -> Option<SpellMatched> {
        let arm: Vec<(f64, f64)> = (0..=10)
            .map(|i| (offset.0 + i as f64 * 5.0, offset.1 + i as f64 * 7.0))
            .collect();
        let leg: Vec<(f64, f64)> = (0..=10)
            .map(|i| {
                (
                    offset.0 + 50.0 + i as f64 * 5.0,
                    offset.1 + 70.0 - i as f64 * 7.0,
                )
            })
            .collect();
        for (x, y) in arm.iter().chain(leg.iter()) {
            tracker.observe_frame(&[touch(0, *x, *y)], &[], now, field_sets);
        }
        tracker.observe_frame(&[], &[], now, field_sets)
    }

    /// A single-field set covering `region` - `enabled` toggles the
    /// set's participation (SPELLS.md's field exclusion tests).
    fn field_set(region: Region, enabled: bool) -> tangible_objects_model::FieldSet {
        tangible_objects_model::FieldSet {
            name: tangible_objects_model::FieldSetName::new("board"),
            window: None,
            stability: FrameCount::new(2),
            fields: vec![tangible_objects_model::Field {
                name: tangible_objects_model::FieldName::new("a1"),
                shape: region.into(),
            }],
            suppress: false,
            policy: FieldPolicy::default(),
            enabled,
        }
    }

    #[test]
    fn training_derives_template_and_corridor() {
        let mut tracker = GestureTracker::new();
        tracker.start_training(SpellName::new("learned-v"), SpellArming::Free, None);
        let now = Instant::now();
        // Three repetitions at slight offsets - each returns None
        // (the episode is captured, not matched).
        assert!(draw_v(&mut tracker, (100.0, 100.0), now).is_none());
        assert!(tracker.is_training());
        assert!(draw_v(&mut tracker, (103.0, 98.0), now).is_none());
        assert!(draw_v(&mut tracker, (97.0, 102.0), now).is_none());
        assert!(!tracker.is_training());

        let spell = tracker
            .take_trained_spell()
            .expect("three repetitions should finish the session");
        assert_eq!(spell.name.as_str(), "learned-v");
        assert_eq!(spell.fingers.as_usize(), 1);
        assert_eq!(spell.strokes.len(), 1);
        assert!(spell.corridor.as_f64() >= 5.0);
        assert!(spell.corridor.as_f64() < 15.0);

        // The trained spell itself matches a drawn V.
        tracker.add_spell(spell);
        assert!(draw_v(&mut tracker, (200.0, 200.0), now).is_some());
    }

    #[test]
    fn free_gesture_dispatches_spell() {
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::Free));
        let matched = draw_v(&mut tracker, (100.0, 100.0), Instant::now()).expect("V should match");
        assert_eq!(matched.name.as_str(), "V");
        assert!(matched.score.as_f64() < 15.0);
    }

    #[test]
    fn short_contact_is_no_gesture() {
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::Free));
        let now = Instant::now();
        tracker.observe_frame(&[touch(0, 10.0, 10.0)], &[], now, &[]);
        tracker.observe_frame(&[touch(0, 12.0, 10.0)], &[], now, &[]);
        assert!(tracker.observe_frame(&[], &[], now, &[]).is_none());
    }

    #[test]
    fn wrong_shape_does_not_dispatch() {
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::Free));
        let now = Instant::now();
        for i in 0..=10 {
            tracker.observe_frame(&[touch(0, 10.0 + i as f64 * 8.0, 10.0)], &[], now, &[]);
        }
        assert!(tracker.observe_frame(&[], &[], now, &[]).is_none());
    }

    #[test]
    fn suppression_covers_only_armed_episodes() {
        let zone = Region {
            x_min: Millimeters::new(0.0),
            y_min: Millimeters::new(0.0),
            x_max: Millimeters::new(300.0),
            y_max: Millimeters::new(300.0),
        };
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::ExclusiveZone { region: zone }));
        let now = Instant::now();
        for i in 0..=10 {
            tracker.observe_frame(&[touch(0, 10.0 + i as f64 * 5.0, 10.0)], &[], now, &[]);
        }
        // Zone-armed episode: every episode slot is withheld.
        assert!(tracker.gesture_slots(now).contains(&0.into()));
    }

    #[test]
    fn unarmed_episodes_flow_through() {
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::Free));
        let now = Instant::now();
        for i in 0..=10 {
            tracker.observe_frame(&[touch(0, 10.0 + i as f64 * 5.0, 10.0)], &[], now, &[]);
        }
        // `free` never suppresses - a normal drag passes through.
        assert!(tracker.gesture_slots(now).is_empty());
    }

    #[test]
    fn exclusive_zone_arms_inside_strokes() {
        let zone = Region {
            x_min: Millimeters::new(0.0),
            y_min: Millimeters::new(0.0),
            x_max: Millimeters::new(300.0),
            y_max: Millimeters::new(300.0),
        };
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::ExclusiveZone { region: zone }));
        let now = Instant::now();
        // Entirely inside the zone.
        assert!(draw_v(&mut tracker, (100.0, 100.0), now).is_some());
    }

    #[test]
    fn exclusive_zone_rejects_strokes_leaving_the_zone() {
        let zone = Region {
            x_min: Millimeters::new(0.0),
            y_min: Millimeters::new(0.0),
            x_max: Millimeters::new(120.0),
            y_max: Millimeters::new(120.0),
        };
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::ExclusiveZone { region: zone }));
        let now = Instant::now();
        // The stroke starts inside but crosses the zone boundary.
        assert!(draw_v(&mut tracker, (100.0, 100.0), now).is_none());
    }

    /// Three identical V strokes spaced 100 mm apart - a
    /// three-finger spell every V-prefixed live stroke stays viable
    /// for until the finger count or the deadline says otherwise.
    fn three_finger_spell() -> Spell {
        let mut spell = v_spell(SpellArming::Free);
        spell.name = SpellName::new("tri");
        spell.fingers = FingerCount::new(3);
        spell.strokes = (0..3)
            .map(|k| {
                let x = k as f64 * 100.0;
                StrokePolyline::new(vec![
                    Vec2::new(x, 0.0),
                    Vec2::new(x + 30.0, 40.0),
                    Vec2::new(x + 60.0, 0.0),
                ])
            })
            .collect();
        spell
    }

    /// Feeds `points` to slot 0 across successive frames 10 ms
    /// apart starting at `t0`.
    fn feed(tracker: &mut GestureTracker, points: &[(f64, f64)], t0: Instant) {
        for (i, &(x, y)) in points.iter().enumerate() {
            tracker.observe_frame(
                &[touch(0, x, y)],
                &[],
                t0 + Duration::from_millis(i as u64 * 10),
                &[],
            );
        }
    }

    #[test]
    fn finger_deadline_drops_underfilled_spells() {
        // One finger down on a three-finger spell: in the race
        // while more fingers could land, out after the window.
        let mut tracker = GestureTracker::new();
        tracker.add_spell(three_finger_spell());
        let t0 = Instant::now();
        feed(
            &mut tracker,
            &[(100.0, 100.0), (115.0, 120.0), (130.0, 140.0)],
            t0,
        );
        let candidates = tracker.live_candidates(t0 + Duration::from_millis(200));
        assert!(candidates.iter().any(|c| c.name.as_str() == "tri"));
        let candidates = tracker.live_candidates(t0 + Duration::from_millis(600));
        assert!(candidates.iter().all(|c| c.name.as_str() != "tri"));
    }

    #[test]
    fn finger_deadline_rolls_with_new_fingers() {
        // The window measures from the *latest* finger-down - the
        // three-finger spell keeps a finger outstanding, so only a
        // rolling deadline keeps it a candidate.
        let mut tracker = GestureTracker::new();
        tracker.add_spell(three_finger_spell());
        let t0 = Instant::now();
        feed(
            &mut tracker,
            &[(100.0, 100.0), (115.0, 120.0), (130.0, 140.0)],
            t0,
        );
        // Second finger lands at t0+400 - inside the window.
        let t1 = t0 + Duration::from_millis(400);
        tracker.observe_frame(
            &[touch(0, 130.0, 140.0), touch(1, 200.0, 100.0)],
            &[],
            t1,
            &[],
        );
        // t0+800 is past the first finger's window but inside the
        // second's - the spell must still be a candidate.
        let candidates = tracker.live_candidates(t0 + Duration::from_millis(800));
        assert!(candidates.iter().any(|c| c.name.as_str() == "tri"));
    }

    #[test]
    fn finger_deadline_latches_elimination() {
        // A deadline-dropped spell stays out - a late finger does
        // not resurrect the candidacy.
        let mut tracker = GestureTracker::new();
        let mut spell = three_finger_spell();
        spell.fingers = FingerCount::new(2);
        spell.strokes.truncate(2);
        tracker.add_spell(spell);
        let t0 = Instant::now();
        feed(
            &mut tracker,
            &[(100.0, 100.0), (115.0, 120.0), (130.0, 140.0)],
            t0,
        );
        let candidates = tracker.live_candidates(t0 + Duration::from_millis(600));
        assert!(candidates.iter().all(|c| c.name.as_str() != "tri"));
        // Second finger at t0+700 - too late; the spell stays out.
        tracker.observe_frame(
            &[touch(0, 140.0, 150.0), touch(1, 200.0, 100.0)],
            &[],
            t0 + Duration::from_millis(700),
            &[],
        );
        let candidates = tracker.live_candidates(t0 + Duration::from_millis(720));
        assert!(candidates.iter().all(|c| c.name.as_str() != "tri"));
    }

    #[test]
    fn start_spot_arms_only_for_strokes_beginning_inside() {
        let spot = Region {
            x_min: Millimeters::new(0.0),
            y_min: Millimeters::new(0.0),
            x_max: Millimeters::new(80.0),
            y_max: Millimeters::new(80.0),
        };
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::StartSpot { region: spot }));
        let now = Instant::now();
        // Starting far outside the spot never arms.
        assert!(draw_v(&mut tracker, (200.0, 200.0), now).is_none());
        // A stroke starting inside the spot arms - the rest may leave.
        assert!(draw_v(&mut tracker, (40.0, 10.0), now).is_some());
    }

    #[test]
    fn five_finger_tap_arms_the_next_episode() {
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::FiveFingerTap { hand: None }));
        let now = Instant::now();

        // The unarmed V must not match.
        assert!(draw_v(&mut tracker, (100.0, 100.0), now).is_none());

        // Tap: five contacts down together, all lifted within the
        // tap window.
        let five: Vec<TouchPoint> = (0..5)
            .map(|i| touch(i, 300.0 + i as f64 * 10.0, 300.0))
            .collect();
        tracker.observe_frame(&five, &[], now, &[]);
        tracker.observe_frame(&[], &[], now + std::time::Duration::from_millis(80), &[]);
        // Next episode armed - drawn with a single finger.
        assert!(
            draw_v(
                &mut tracker,
                (100.0, 100.0),
                now + std::time::Duration::from_millis(100),
            )
            .is_some()
        );
    }

    #[test]
    fn five_finger_tap_identifies_the_hand() {
        // Alice's splayed five-finger constellation - the same one
        // `HandProfile`'s model tests use.
        let alice_points: Vec<Vec2<Millimeters>> = vec![
            Vec2::new(0.0, 40.0),
            Vec2::new(35.0, 15.0),
            Vec2::new(65.0, 0.0),
            Vec2::new(95.0, 20.0),
            Vec2::new(110.0, 55.0),
        ];
        let mut tracker = GestureTracker::new();
        tracker.add_hand(HandProfile::from_points(
            "alice",
            &alice_points,
            Millimeters::new(8.0),
        ));
        tracker.add_spell(v_spell(SpellArming::FiveFingerTap {
            hand: Some(HandName::new("alice")),
        }));
        let now = Instant::now();
        let tap = |points: &[Vec2<Millimeters>]| -> Vec<TouchPoint> {
            points
                .iter()
                .enumerate()
                .map(|(i, pos)| touch(i as u32, pos.x + 200.0, pos.y + 200.0))
                .collect()
        };

        // A constellation that is not Alice's never arms the spell.
        let stranger: Vec<Vec2<Millimeters>> = alice_points
            .iter()
            .map(|pos| Vec2::new(pos.x * 0.4, pos.y * 0.4))
            .collect();
        tracker.observe_frame(&tap(&stranger), &[], now, &[]);
        tracker.observe_frame(&[], &[], now + std::time::Duration::from_millis(80), &[]);
        assert!(
            draw_v(
                &mut tracker,
                (100.0, 100.0),
                now + std::time::Duration::from_millis(100),
            )
            .is_none()
        );

        // Alice's tap arms her spell - the episode itself may use
        // fewer fingers.
        tracker.observe_frame(&tap(&alice_points), &[], now, &[]);
        tracker.observe_frame(&[], &[], now + std::time::Duration::from_millis(80), &[]);
        assert!(
            draw_v(
                &mut tracker,
                (100.0, 100.0),
                now + std::time::Duration::from_millis(100),
            )
            .is_some()
        );
    }

    #[test]
    fn tangible_chord_uses_the_wand_trajectory() {
        let pattern = PatternName::new("wand");
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::TangibleChord {
            pattern: Some(pattern.clone()),
        }));
        let now = Instant::now();

        let wand = |x: f64, y: f64| TrackedTangible {
            id: TangibleId::new(7),
            pattern_id: PatternId::new(1),
            pattern_name: pattern.clone(),
            center: Vec2::new(x, y),
            rotation_rad: RotationRad::ZERO,
            pins: PinPositions::default(),
            pending: false,
            pending_frames: FrameCount::new(0),
            spawn_stability: FrameCount::new(0),
            frames_since_match: FrameCount::new(0),
        };

        // Drag the wand along the V.
        let mut points: Vec<(f64, f64)> = (0..=10)
            .map(|i| (100.0 + i as f64 * 5.0, 100.0 + i as f64 * 7.0))
            .collect();
        points.extend((0..=10).map(|i| (150.0 + i as f64 * 5.0, 170.0 - i as f64 * 7.0)));
        for (x, y) in &points {
            tracker.observe_frame(&[], &[wand(*x, *y)], now, &[]);
        }
        // Lift the wand - completes the spell.
        let matched = tracker
            .observe_frame(&[], &[], now, &[])
            .expect("wand V should match");
        assert_eq!(matched.name.as_str(), "V");
    }

    #[test]
    fn field_blocks_strokes_starting_inside() {
        let region = Region {
            x_min: Millimeters::new(0.0),
            y_min: Millimeters::new(0.0),
            x_max: Millimeters::new(150.0),
            y_max: Millimeters::new(150.0),
        };
        let fields = vec![field_set(region, true)];
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::Free));
        let now = Instant::now();
        // A stroke whose first contact lands inside an enabled field
        // is never a gesture candidate.
        assert!(draw_v_in_fields(&mut tracker, (10.0, 10.0), now, &fields).is_none());
        // A disabled field set does not exclude strokes.
        let disabled = vec![field_set(region, false)];
        assert!(draw_v_in_fields(&mut tracker, (10.0, 10.0), now, &disabled).is_some());
        // Strokes starting outside the field still match.
        assert!(draw_v_in_fields(&mut tracker, (200.0, 200.0), now, &fields).is_some());
    }

    #[test]
    fn field_block_holds_for_the_contacts_lifetime() {
        let region = Region {
            x_min: Millimeters::new(0.0),
            y_min: Millimeters::new(0.0),
            x_max: Millimeters::new(50.0),
            y_max: Millimeters::new(50.0),
        };
        let fields = vec![field_set(region, true)];
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::Free));
        let now = Instant::now();
        // Down inside the field, then drag far outside it - the
        // stroke stays blocked for the contact's whole lifetime.
        tracker.observe_frame(&[touch(0, 10.0, 10.0)], &[], now, &fields);
        for i in 1..=20 {
            tracker.observe_frame(&[touch(0, 10.0 + i as f64 * 10.0, 10.0)], &[], now, &fields);
        }
        assert!(tracker.observe_frame(&[], &[], now, &fields).is_none());
    }

    #[test]
    fn chord_spell_does_not_match_touch_episodes() {
        let mut tracker = GestureTracker::new();
        tracker.add_spell(v_spell(SpellArming::TangibleChord {
            pattern: Some(PatternName::new("wand")),
        }));
        let now = Instant::now();
        // The same V as a finger gesture is not armed.
        assert!(draw_v(&mut tracker, (100.0, 100.0), now).is_none());
    }
}
