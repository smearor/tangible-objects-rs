use std::collections::HashMap;
use std::collections::HashSet;

use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::SmoothingAlpha;
use tangible_objects_model::Calibration;
use tangible_objects_model::CandidateCount;
use tangible_objects_model::CandidateIndices;
use tangible_objects_model::CandidateReport;
use tangible_objects_model::CompletionConfig;
use tangible_objects_model::ContactCount;
use tangible_objects_model::DeadZone;
use tangible_objects_model::DeadZoneHit;
use tangible_objects_model::DeadZoneName;
use tangible_objects_model::DeadZones;
use tangible_objects_model::FieldCount;
use tangible_objects_model::FieldPolicy;
use tangible_objects_model::FieldSet;
use tangible_objects_model::FieldSetCount;
use tangible_objects_model::FieldSetName;
use tangible_objects_model::FigureColor;
use tangible_objects_model::FrameCount;
use tangible_objects_model::HandName;
use tangible_objects_model::HandProfile;
use tangible_objects_model::Owner;
use tangible_objects_model::PatternBuf;
use tangible_objects_model::PatternId;
use tangible_objects_model::PatternMatch;
use tangible_objects_model::PatternName;
use tangible_objects_model::PatternSet;
use tangible_objects_model::ProfileClaimed;
use tangible_objects_model::ProfileFile;
use tangible_objects_model::ProfileLookup;
use tangible_objects_model::ProfileLookupMatch;
use tangible_objects_model::ProfileReleased;
use tangible_objects_model::RawEvent;
use tangible_objects_model::Region;
use tangible_objects_model::RegistrationError;
use tangible_objects_model::SlotSet;
use tangible_objects_model::Spell;
use tangible_objects_model::SpellArming;
use tangible_objects_model::SpellCandidate;
use tangible_objects_model::SpellDiagnostics;
use tangible_objects_model::SpellMatched;
use tangible_objects_model::SpellName;
use tangible_objects_model::StageName;
use tangible_objects_model::TakenIndices;
use tangible_objects_model::TangiblePattern;
use tangible_objects_model::TouchPoint;
use tangible_objects_model::TouchPointSlot;
use tangible_objects_model::TouchSet;
use tangible_objects_model::TrackedSet;
use tracing::debug;
use tracing::warn;

use super::EngineEvent;
use super::EngineFrame;
use super::FieldCellStats;
use super::FieldTracker;
use super::GestureTracker;
use super::RemovedRegistrations;
use super::TouchState;
use super::Tracker;
use super::Trajectory;
use super::smoothed_contacts::SmoothedContacts;

/// Default EMA smoothing factor for tracked poses.
pub const DEFAULT_EMA_ALPHA: SmoothingAlpha = SmoothingAlpha::new(0.4);

/// Default association radius between a match and a tracked tangible.
pub const DEFAULT_MAX_CENTER_DISTANCE: Millimeters = Millimeters::new(200.0);

/// Default number of frames a tangible survives without a match.
pub const DEFAULT_MAX_FRAMES_WITHOUT_MATCH: FrameCount = FrameCount::new(30);

/// Headless detection engine: slot state machine + pattern matching +
/// frame-to-frame tracking.
///
/// Feed [`RawEvent`]s via [`Engine::process`]; every `SYN_REPORT` produces an
/// [`EngineFrame`] with the frame's matches, touches and domain events, and
/// updates the tracker.
pub struct Engine {
    /// Slot state machine: accumulates `ABS_MT_*` events into active
    /// contacts between `SYN_REPORT` boundaries.
    touch_state: TouchState,
    /// Loaded figure patterns evaluated against every frame's touches.
    patterns: PatternBuf,
    /// Frame-to-frame tracker: nearest-neighbor association, EMA
    /// smoothing, slot bindings and expiry hysteresis.
    tracker: Tracker,
    /// Occupancy tracking for single-contact field sets.
    fields: FieldTracker,
    /// Per-slot gesture trajectories and spell dispatch (SPELLS.md).
    gestures: GestureTracker,
    /// Raw-to-millimeter conversion derived from the device's `ABS_INFO`,
    /// possibly overridden by the device profile. `None` on replays
    /// without an evtest header.
    calibration: Option<Calibration>,
    /// Missing-pin completion configuration (claim radius, max missing
    /// pins, persistence, suppression mode).
    completion: CompletionConfig,
    /// Next free pattern ID for dynamic registrations - monotonic, freed
    /// IDs are never reused (DYNAMIC_PROFILES.md decision).
    next_pattern_id: PatternId,
    /// Owner (registering application) per dynamically added pattern.
    pattern_owners: HashMap<PatternId, Option<Owner>>,
    /// Patterns an application *claimed* rather than registered
    /// (`claim_pattern`). Claimed profiles predate their owner -
    /// statically loaded or released - so owner cleanup releases
    /// them back to owner-less instead of unregistering them.
    claimed_patterns: HashSet<PatternId>,
    /// Claimed patterns that were *disabled* before the claim and got
    /// enabled by it (`claim_pattern(..., enable: true)`). Owner
    /// cleanup reverts that activation so an "inactive by default"
    /// profile returns to its default state when the claiming
    /// application goes away.
    claim_enabled: HashSet<PatternId>,
    /// Owner per dynamically added field set, keyed by set name.
    field_set_owners: HashMap<FieldSetName, Option<Owner>>,
    /// Blacklisted surface positions - contacts inside are dropped at
    /// ingest like `edge_margin` ghosts.
    dead_zones: DeadZones,
    /// Owner per dynamically added dead zone, keyed by zone name.
    dead_zone_owners: HashMap<DeadZoneName, Option<Owner>>,
    /// Owner per dynamically registered spell, keyed by spell name.
    spell_owners: HashMap<SpellName, Option<Owner>>,
    /// Owner per dynamically registered handprint, keyed by hand
    /// name.
    hand_owners: HashMap<HandName, Option<Owner>>,
    /// Touches dropped by dead-zone filtering on the last processed
    /// frame - the ingest-level suppression counter.
    dead_zone_filtered: ContactCount,
    /// Touches dropped by edge-margin filtering on the last processed
    /// frame - ghost contacts near the device edges.
    edge_filtered: ContactCount,
    /// Active contacts before ingest filtering on the last processed
    /// frame - edge + dead-zone + surviving touches.
    incoming_contacts: ContactCount,
    /// Previous frame's touches - used to emit `TouchPointsUpdated` only
    /// on actual change.
    prev_touches: Vec<TouchPoint>,
    /// Edge margin in millimeters — touches inside it are treated as ghost
    /// contacts and excluded from the frame before matching.
    edge_margin: Millimeters,
    /// Last smoothed position per slot, keyed with the tracking ID so a
    /// new contact on the same slot restarts at its raw position.
    smoothed: SmoothedContacts,
    /// A matching-relevant input changed outside the touch set
    /// (SKIP_UNCHANGED.md): pattern registration, completion config or
    /// edge margin. Consumed by one generic pass in `process_inner` so
    /// a changed configuration re-runs matching even on a still board.
    matching_dirty: bool,
    /// Touches as of the last generic matching pass (SKIP_UNCHANGED.md
    /// jitter fallback): the gate compares against this baseline, not
    /// the previous frame - cumulative drift beyond
    /// [`GENERIC_MIN_MOVEMENT`] still re-runs matching, while per-frame
    /// panel noise below the threshold keeps it closed.
    generic_touches: Vec<TouchPoint>,
}

/// Movement per contact that counts as "changed" for the generic
/// matching gate (SKIP_UNCHANGED.md): above typical panel position
/// jitter, far below meaningful figure movement (tolerances are 3-5 mm).
/// Tune if the target panel jitters harder.
const GENERIC_MIN_MOVEMENT: Millimeters = Millimeters::new(1.0);

impl Engine {
    /// Creates an engine with the given figure patterns and default
    /// tracker parameters.
    pub fn new(patterns: impl Into<PatternBuf>) -> Self {
        let patterns: PatternBuf = patterns.into();
        let next_pattern_id = patterns.next_id();
        Self {
            touch_state: TouchState::new(),
            patterns,
            tracker: Tracker::new(
                DEFAULT_EMA_ALPHA,
                DEFAULT_MAX_CENTER_DISTANCE,
                DEFAULT_MAX_FRAMES_WITHOUT_MATCH,
            ),
            fields: FieldTracker::new(),
            gestures: GestureTracker::new(),
            completion: CompletionConfig::default(),
            next_pattern_id,
            pattern_owners: HashMap::new(),
            claimed_patterns: HashSet::new(),
            claim_enabled: HashSet::new(),
            field_set_owners: HashMap::new(),
            dead_zones: DeadZones::default(),
            dead_zone_owners: HashMap::new(),
            spell_owners: HashMap::new(),
            hand_owners: HashMap::new(),
            dead_zone_filtered: ContactCount::default(),
            edge_filtered: ContactCount::default(),
            incoming_contacts: ContactCount::default(),
            calibration: None,
            prev_touches: Vec::new(),
            edge_margin: Millimeters::new(0.0),
            smoothed: SmoothedContacts::default(),
            matching_dirty: false,
            generic_touches: Vec::new(),
        }
    }

    /// Sets the device calibration used for raw-to-mm conversion.
    /// Replaces the spell set (`set_spells` in the load path).
    pub fn set_spells(&mut self, spells: Vec<Spell>) {
        self.gestures.set_spells(spells);
    }

    /// Registers a spell at runtime (`Register`/`Registration::Spell`).
    ///
    /// Rejects an `exclusive-zone` spell whose region overlaps a
    /// field - the zone reserves its area for gestures while the
    /// field expects occupancy (SPELLS.md's zone/field exclusion).
    pub fn add_spell(
        &mut self,
        spell: Spell,
        owner: Option<Owner>,
    ) -> Result<(), RegistrationError> {
        if let SpellArming::ExclusiveZone { region } = &spell.arming {
            for set in self.fields.sets() {
                for field in &set.fields {
                    if region.overlaps(&field.shape.bounding_region()) {
                        return Err(RegistrationError::SpellZoneOverlapsField(
                            spell.name.clone(),
                            field.name.clone(),
                        ));
                    }
                }
            }
        }
        self.spell_owners.insert(spell.name.clone(), owner);
        self.gestures.add_spell(spell);
        Ok(())
    }

    /// Exclusive spell zones (SPELLS.md): regions where contacts
    /// never form NEW tangible matches - incumbent re-matching is
    /// unaffected, so tracked tangibles may be dragged through.
    fn spell_zones(&self) -> impl Iterator<Item = Region> + '_ {
        self.gestures
            .spells()
            .iter()
            .filter_map(|s| match &s.arming {
                SpellArming::ExclusiveZone { region } => Some(*region),
                _ => None,
            })
    }

    /// Unregisters a spell - `false` when unknown.
    pub fn remove_spell(&mut self, name: &SpellName) -> bool {
        self.spell_owners.remove(name);
        self.gestures.remove_spell(name)
    }

    /// Owner recorded for a spell, if any.
    pub fn spell_owner(&self, name: &SpellName) -> Option<&Owner> {
        self.spell_owners.get(name).and_then(Option::as_ref)
    }

    /// Flips a spell's `enabled` flag (`SetSpellEnabled` command) -
    /// `false` when unknown.
    pub fn set_spell_enabled(&mut self, name: &SpellName, enabled: bool) -> bool {
        self.gestures.set_spell_enabled(name, enabled)
    }

    /// Sets a spell's match corridor (`SetSpellCorridor` command) -
    /// `false` when unknown.
    pub fn set_spell_corridor(&mut self, name: &SpellName, corridor: Millimeters) -> bool {
        self.gestures.set_spell_corridor(name, corridor)
    }

    /// Replaces the handprint set (`hands.d` load path).
    pub fn set_hands(&mut self, hands: Vec<HandProfile>) {
        self.gestures.set_hands(hands);
    }

    /// Registers a handprint at runtime
    /// (`Register`/`Registration::HandProfile`, SPELLS.md's per-user
    /// spells).
    pub fn add_hand(&mut self, hand: HandProfile, owner: Option<Owner>) {
        self.hand_owners.insert(hand.name.clone(), owner);
        self.gestures.add_hand(hand);
    }

    /// Unregisters a handprint - `false` when unknown.
    pub fn remove_hand(&mut self, name: &HandName) -> bool {
        self.hand_owners.remove(name);
        self.gestures.remove_hand(name)
    }

    /// The registered handprints.
    pub fn hands(&self) -> &[HandProfile] {
        self.gestures.hands()
    }

    /// The registered spells.
    pub fn spells(&self) -> &[Spell] {
        self.gestures.spells()
    }

    /// Live gesture trajectories per slot (debug overlay source).
    pub fn gesture_trajectories(&self) -> &HashMap<TouchPointSlot, Trajectory> {
        self.gestures.trajectories()
    }

    /// Last dispatched episode's match evaluation - the best
    /// candidate's per-stroke Fréchet scores vs corridor
    /// (SPELLS.md's debug view).
    pub fn spell_diagnostics(&self) -> Option<&SpellDiagnostics> {
        self.gestures.spell_diagnostics()
    }

    /// Spells still "in the race" of the in-progress gesture
    /// episode - enabled, live-armed and finger-compatible
    /// (overlay's candidate readout). `&mut self` because
    /// eliminations latch for the episode's lifetime.
    pub fn live_spell_candidates(&mut self) -> Vec<SpellCandidate> {
        self.gestures.live_candidates(std::time::Instant::now())
    }

    /// Repetitions the armed spell-training session captured and
    /// its target - `None` while no `TrainSpell` is armed
    /// (SPELLS.md's training progress).
    pub fn spell_training_progress(&self) -> Option<(usize, usize)> {
        self.gestures.training_progress()
    }

    /// Slots inside an armed gesture episode - the spell
    /// suppression set (SPELLS.md).
    pub fn gesture_slots(&self) -> SlotSet {
        self.gestures.gesture_slots(std::time::Instant::now())
    }

    /// Arms spell training (`TrainSpell` command): the next
    /// `repetitions` consistent gesture episodes become the
    /// template instead of matching (`None` → the default
    /// [`crate::engine::spell_training::SPELL_TRAINING_REPETITIONS`];
    /// SPELLS.md's learn-by-repetition).
    pub fn start_spell_training(
        &mut self,
        name: SpellName,
        arming: SpellArming,
        repetitions: Option<usize>,
    ) {
        self.gestures.start_training(name, arming, repetitions);
    }

    /// Whether a spell-training session is currently capturing.
    pub fn is_spell_training(&self) -> bool {
        self.gestures.is_training()
    }

    /// The finished trained spell, once - the device loop registers
    /// it persistently (SPELLS.md).
    pub fn take_trained_spell(&mut self) -> Option<Spell> {
        self.gestures.take_trained_spell()
    }

    pub fn set_calibration(&mut self, calibration: Calibration) {
        self.calibration = Some(calibration);
        self.touch_state.set_calibration(calibration);
    }

    /// Currently configured calibration, if any.
    pub fn calibration(&self) -> Option<Calibration> {
        self.calibration
    }

    /// Loads occupancy field sets (SINGLE_CONTACT_FIELD.md). Sets with
    /// overlapping fields are rejected inside the tracker.
    pub fn set_fields(&mut self, sets: Vec<FieldSet>) {
        self.fields.set_fields(sets);
    }

    /// Whether occupancy field sets are loaded.
    pub fn has_fields(&self) -> bool {
        self.fields.has_sets()
    }

    /// Sets the missing-pin completion configuration
    /// (TRACKING_STABILIZATION.md).
    pub fn set_completion(&mut self, completion: CompletionConfig) {
        self.completion = completion;
        self.matching_dirty = true;
    }

    /// The active completion configuration.
    pub fn completion(&self) -> CompletionConfig {
        self.completion
    }

    /// Registers a pattern at runtime (DYNAMIC_PROFILES.md).
    ///
    /// The new pattern gets a fresh monotonic [`PatternId`]; its
    /// fingerprint is collision-checked against every existing pattern -
    /// on collision the registration is rejected and nothing changes.
    /// Returns the assigned `PatternId`.
    pub fn add_pattern(
        &mut self,
        profile: &ProfileFile,
        owner: Option<Owner>,
    ) -> Result<PatternId, RegistrationError> {
        self.check_pattern_collision(profile, None)?;
        let id = self.next_pattern_id;
        self.next_pattern_id = id.next();
        self.pattern_owners.insert(id, owner);
        self.patterns.push(profile.to_pattern(id));
        self.matching_dirty = true;
        Ok(id)
    }

    /// Replaces a registered pattern's geometry/name while keeping its
    /// ID (`UpdateProfile`). The collision check excludes the pattern
    /// itself; already-tracked tangibles keep their recorded pose - the
    /// update applies to new matches.
    pub fn update_pattern(
        &mut self,
        id: PatternId,
        profile: &ProfileFile,
    ) -> Result<(), RegistrationError> {
        if self.patterns.by_id(id).is_none() {
            return Err(RegistrationError::PatternNotFound(id));
        }
        self.check_pattern_collision(profile, Some(id))?;
        if let Some(pattern) = self.patterns.by_id_mut(id) {
            *pattern = profile.to_pattern(id);
            self.matching_dirty = true;
        }
        Ok(())
    }

    /// Renames a registered pattern in place - ID, geometry and
    /// tracked incumbents are untouched. Names are display labels;
    /// patterns are keyed by [`PatternId`], so duplicate names do not
    /// collide.
    pub fn rename_pattern(
        &mut self,
        id: PatternId,
        name: PatternName,
    ) -> Result<(), RegistrationError> {
        match self.patterns.by_id_mut(id) {
            Some(pattern) => {
                pattern.name = name;
                Ok(())
            }
            None => Err(RegistrationError::PatternNotFound(id)),
        }
    }

    /// Fingerprint check of `profile` against all patterns except
    /// `except` (used by add/update).
    fn check_pattern_collision(
        &self,
        profile: &ProfileFile,
        except: Option<PatternId>,
    ) -> Result<(), RegistrationError> {
        let pattern = profile.to_pattern(PatternId::new(0));
        if let Some(points) = pattern.ref_points.as_deref()
            && let Some(existing) = self.patterns.find_matching(points.into(), except)
        {
            return Err(RegistrationError::FingerprintCollision(
                existing.name.clone(),
            ));
        }
        Ok(())
    }

    /// Removes a pattern by ID (dynamic unregister). Its ID is never
    /// reused. Returns `true` when a pattern was removed.
    pub fn remove_pattern(&mut self, id: PatternId) -> bool {
        self.pattern_owners.remove(&id);
        self.claimed_patterns.remove(&id);
        self.claim_enabled.remove(&id);
        let before = self.patterns.len();
        self.patterns.retain(|pattern| pattern.id != id);
        if self.patterns.len() != before {
            self.matching_dirty = true;
            true
        } else {
            false
        }
    }

    /// Owner recorded for a pattern, if any.
    pub fn pattern_owner(&self, id: PatternId) -> Option<&Owner> {
        self.pattern_owners.get(&id).and_then(Option::as_ref)
    }

    /// The pattern with `id`, if registered.
    pub fn pattern(&self, id: PatternId) -> Option<&TangiblePattern> {
        self.patterns.by_id(id)
    }

    /// Compares `profile` against the registered patterns - the
    /// `profileLookup`/`find_profile` check applications run before
    /// registering to tell "already loaded" from "free to register".
    ///
    /// Reports the first pattern whose fingerprint the candidate fits
    /// within its tolerances (the same collision [`Self::add_pattern`]
    /// rejects on, evaluated on the distance fingerprints so profiles
    /// without stored points compare too), plus whether the
    /// fingerprints are elementwise identical.
    pub fn lookup_profile(&self, profile: &ProfileFile) -> ProfileLookup {
        let candidate = profile.to_pattern(PatternId::new(0));
        let matching = self
            .patterns
            .iter()
            .find(|existing| {
                candidate.num_points == existing.num_points
                    && candidate.sorted_distances.len() == existing.sorted_distances.len()
                    && candidate
                        .sorted_distances
                        .deviations(&existing.sorted_distances)
                        .iter()
                        .enumerate()
                        .all(|(i, deviation)| {
                            deviation.as_millimeters() <= existing.tolerance_at(i).as_millimeters()
                        })
            })
            .map(|existing| ProfileLookupMatch {
                pattern_id: existing.id,
                name: existing.name.clone(),
                owner: self.pattern_owner(existing.id).cloned(),
                identical: candidate.sorted_distances == existing.sorted_distances,
            });
        ProfileLookup { matching }
    }

    /// Claims the owner-less profile `id` for `owner` (`ClaimProfile`
    /// command) - the application adopts a statically loaded or
    /// released profile; owner cleanup releases it back to owner-less
    /// instead of unregistering it. Re-claiming by the same owner is
    /// idempotent; a profile owned by a different application is
    /// rejected. Callers address the profile by ID -
    /// `lookup_profile`'s match carries it - since profile names are
    /// not unique. `enable` activates a disabled profile in the same
    /// operation; owner cleanup reverts that activation so an
    /// "inactive by default" profile returns to its default state.
    pub fn claim_pattern(
        &mut self,
        id: PatternId,
        owner: Owner,
        enable: bool,
    ) -> Result<ProfileClaimed, RegistrationError> {
        let Some(name) = self.patterns.by_id(id).map(|pattern| pattern.name.clone()) else {
            return Err(RegistrationError::PatternNotFound(id));
        };
        match self.pattern_owner(id) {
            None => {
                self.pattern_owners.insert(id, Some(owner));
                self.claimed_patterns.insert(id);
            }
            Some(current) if *current == owner => {}
            Some(current) => {
                return Err(RegistrationError::ProfileAlreadyOwned(
                    name,
                    current.clone(),
                ));
            }
        }
        // Enabling via the claim is tracked so owner cleanup can
        // revert it - only activations done here count, a profile
        // that was already enabled keeps its state.
        if enable
            && let Some(pattern) = self.patterns.by_id_mut(id)
            && !pattern.enabled
        {
            pattern.enabled = true;
            self.claim_enabled.insert(id);
            self.matching_dirty = true;
        }
        Ok(ProfileClaimed {
            pattern_id: id,
            name,
            enabled: self.patterns.by_id(id).is_some_and(|p| p.enabled),
        })
    }

    /// Releases `owner`'s claim on profile `id` (`ReleaseProfile`
    /// command) - the pattern stays registered and keeps matching,
    /// only the owner binding is cleared. `disable` deactivates the
    /// profile in the same operation - the counterpart of
    /// `claim_pattern`'s `enable` for "needed only while the
    /// application runs" profiles.
    pub fn release_pattern(
        &mut self,
        id: PatternId,
        owner: &Owner,
        disable: bool,
    ) -> Result<ProfileReleased, RegistrationError> {
        let Some(name) = self.patterns.by_id(id).map(|pattern| pattern.name.clone()) else {
            return Err(RegistrationError::PatternNotFound(id));
        };
        match self.pattern_owner(id) {
            Some(current) if current == owner => {
                self.pattern_owners.insert(id, None);
                self.claimed_patterns.remove(&id);
                self.claim_enabled.remove(&id);
                if disable
                    && let Some(pattern) = self.patterns.by_id_mut(id)
                    && pattern.enabled
                {
                    pattern.enabled = false;
                    self.matching_dirty = true;
                }
                Ok(ProfileReleased {
                    pattern_id: id,
                    name,
                    enabled: self.patterns.by_id(id).is_some_and(|p| p.enabled),
                })
            }
            _ => Err(RegistrationError::ProfileNotOwnedBy(name, owner.clone())),
        }
    }

    /// Enables or disables a pattern at runtime (`SetProfileEnabled`
    /// command). Disabled patterns stay registered but produce no
    /// matches; their incumbent tracks die as ordinary misses. Returns
    /// `false` when no pattern with `id` is registered.
    pub fn set_pattern_enabled(&mut self, id: PatternId, enabled: bool) -> bool {
        let Some(pattern) = self.patterns.by_id_mut(id) else {
            return false;
        };
        pattern.enabled = enabled;
        self.matching_dirty = true;
        true
    }

    /// Overrides a pattern's declared render color at runtime
    /// (`SetProfileColor` command) - session-only, display concern
    /// (no `matching_dirty`: geometry unchanged). Returns `false`
    /// when no pattern with `id` is registered.
    pub fn set_pattern_color(&mut self, id: PatternId, color: FigureColor) -> bool {
        let Some(pattern) = self.patterns.by_id_mut(id) else {
            return false;
        };
        pattern.color = Some(color);
        true
    }

    /// Owner recorded for a field set, if any.
    pub fn field_set_owner(&self, name: &FieldSetName) -> Option<&Owner> {
        self.field_set_owners.get(name).and_then(Option::as_ref)
    }

    /// Enables or disables a field set at runtime
    /// (`SetFieldSetEnabled` command). Disabled sets stay registered
    /// but emit no occupancy events and suppress nothing. Returns
    /// `false` when no set with `name` is registered.
    pub fn set_field_set_enabled(&mut self, name: &FieldSetName, enabled: bool) -> bool {
        self.fields.set_enabled(name, enabled)
    }

    /// Distinct pipeline stage scopes present on registered patterns
    /// (EVENT_PIPELINE.md) - the daemon keeps a stage alive for each.
    pub fn stage_scopes(&self) -> impl Iterator<Item = &StageName> {
        self.patterns
            .iter()
            .filter_map(|pattern| pattern.stage.as_ref())
            .collect::<HashSet<_>>()
            .into_iter()
    }

    /// Removes every pattern, field set and dead zone owned by `owner`
    /// (disconnect cleanup). Patterns the owner *claimed* rather than
    /// registered are released back to owner-less - they predate their
    /// owner and must survive it. Returns `(id, name)` pairs for
    /// removed and released patterns plus names for field sets and
    /// dead zones - names let the caller remove persisted files too.
    pub fn remove_by_owner(&mut self, owner: &Owner) -> RemovedRegistrations {
        let (released_patterns, patterns): (Vec<_>, Vec<_>) = self
            .pattern_owners
            .iter()
            .filter(|(_, o)| o.as_ref() == Some(owner))
            .filter_map(|(id, _)| {
                self.patterns
                    .by_id(*id)
                    .map(|pattern| (*id, pattern.name.clone()))
            })
            .partition(|(id, _)| self.claimed_patterns.contains(id));
        for (id, _) in &released_patterns {
            self.pattern_owners.insert(*id, None);
            self.claimed_patterns.remove(id);
            // A profile the claim activated returns to its
            // pre-claim (disabled) state - "inactive by default"
            // profiles stay inactive once their owner is gone.
            if self.claim_enabled.remove(id)
                && let Some(pattern) = self.patterns.by_id_mut(*id)
            {
                pattern.enabled = false;
                self.matching_dirty = true;
            }
        }
        for (id, _) in &patterns {
            self.remove_pattern(*id);
        }
        let set_names: Vec<FieldSetName> = self
            .field_set_owners
            .iter()
            .filter(|(_, o)| o.as_ref() == Some(owner))
            .map(|(name, _)| name.clone())
            .collect();
        for name in &set_names {
            self.remove_field_set(name);
        }
        let zone_names: Vec<DeadZoneName> = self
            .dead_zone_owners
            .iter()
            .filter(|(_, o)| o.as_ref() == Some(owner))
            .map(|(name, _)| name.clone())
            .collect();
        for name in &zone_names {
            self.remove_dead_zone(name);
        }
        let spell_names: Vec<SpellName> = self
            .spell_owners
            .iter()
            .filter(|(_, o)| o.as_ref() == Some(owner))
            .map(|(name, _)| name.clone())
            .collect();
        for name in &spell_names {
            self.remove_spell(name);
        }
        let hand_names: Vec<HandName> = self
            .hand_owners
            .iter()
            .filter(|(_, o)| o.as_ref() == Some(owner))
            .map(|(name, _)| name.clone())
            .collect();
        for name in &hand_names {
            self.remove_hand(name);
        }
        RemovedRegistrations {
            patterns,
            released_patterns,
            field_sets: set_names,
            dead_zones: zone_names,
            spells: spell_names,
            hands: hand_names,
        }
    }

    /// Adds an occupancy field set at runtime; rejected on overlapping
    /// fields or duplicate set name. A `passthrough` policy wins over
    /// `suppress = true` - the flag is cleared with a warning
    /// (FIELD_SET_PASSTHROUGH.md).
    pub fn add_field_set(
        &mut self,
        mut set: FieldSet,
        owner: Option<Owner>,
    ) -> Result<(), RegistrationError> {
        if set.has_policy_conflict() {
            warn!(set = %set.name, "field set combines policy=passthrough with suppress=true - passthrough wins, suppress cleared");
            set.normalize_policy();
        }
        if let Some((a, b, overlap)) = set.overlap_pair() {
            return Err(RegistrationError::FieldsOverlap(
                set.name.clone(),
                a.name.clone(),
                b.name.clone(),
                overlap,
            ));
        }
        if let Some(field) = set.invalid_shape_field() {
            return Err(RegistrationError::InvalidFieldShape(
                set.name.clone(),
                field,
            ));
        }
        if self
            .fields
            .sets()
            .iter()
            .any(|existing| existing.name == set.name)
        {
            return Err(RegistrationError::DuplicateFieldSet(set.name.clone()));
        }
        self.field_set_owners.insert(set.name.clone(), owner);
        self.fields.add_set(set);
        Ok(())
    }

    /// Removes a field set by name. Returns `true` when removed.
    pub fn remove_field_set(&mut self, name: &FieldSetName) -> bool {
        self.field_set_owners.remove(name);
        self.fields.remove_set(name)
    }

    /// Renames a field set - the name is the set's identity, so the
    /// tracker and its owner record re-key together. Propagates the
    /// `DuplicateFieldSet` rejection; `Ok(false)` when `name` does
    /// not exist or already equals `new_name`.
    pub fn rename_field_set(
        &mut self,
        name: &FieldSetName,
        new_name: FieldSetName,
    ) -> Result<bool, RegistrationError> {
        if *name == new_name {
            return Ok(false);
        }
        if self
            .fields
            .sets()
            .iter()
            .any(|existing| existing.name == new_name)
        {
            return Err(RegistrationError::DuplicateFieldSet(new_name));
        }
        let renamed = self.fields.rename_set(name, new_name.clone());
        if renamed && let Some(owner) = self.field_set_owners.remove(name) {
            self.field_set_owners.insert(new_name, owner);
        }
        Ok(renamed)
    }

    /// Changes a field set's contact handling at runtime
    /// (`SetFieldSetPolicy` command) - the policy plus the `suppress`
    /// flag under it; `passthrough` wins over `suppress = true` the
    /// way registration normalizes it. Returns `false` when no set
    /// with `name` is registered.
    pub fn set_field_set_policy(
        &mut self,
        name: &FieldSetName,
        policy: FieldPolicy,
        suppress: bool,
    ) -> bool {
        self.fields.set_policy(name, policy, suppress)
    }

    /// Loads the startup dead-zone set (runtime-store reload).
    pub fn set_dead_zones(&mut self, zones: Vec<DeadZone>) {
        self.dead_zones = zones.into();
    }

    /// Adds a dead zone at runtime; rejected on duplicate zone name.
    pub fn add_dead_zone(
        &mut self,
        zone: DeadZone,
        owner: Option<Owner>,
    ) -> Result<(), RegistrationError> {
        self.dead_zones.register(zone.clone())?;
        self.dead_zone_owners.insert(zone.name.clone(), owner);
        Ok(())
    }

    /// Removes a dead zone by name. Returns `true` when removed.
    pub fn remove_dead_zone(&mut self, name: &DeadZoneName) -> bool {
        self.dead_zone_owners.remove(name);
        self.dead_zones.unregister(name)
    }

    /// Renames a dead zone - the name is the zone's identity, so the
    /// registry and its owner record re-key together. Propagates the
    /// `DuplicateDeadZone` rejection; `Ok(false)` when `name` does
    /// not exist or already equals `new_name`.
    pub fn rename_dead_zone(
        &mut self,
        name: &DeadZoneName,
        new_name: DeadZoneName,
    ) -> Result<bool, RegistrationError> {
        let renamed = self.dead_zones.rename(name, new_name.clone())?;
        if renamed && let Some(owner) = self.dead_zone_owners.remove(name) {
            self.dead_zone_owners.insert(new_name, owner);
        }
        Ok(renamed)
    }

    /// Resizes a dead zone's suppression radius by name. Returns
    /// `true` when the zone exists.
    pub fn set_dead_zone_radius(&mut self, name: &DeadZoneName, radius: Millimeters) -> bool {
        self.dead_zones.set_radius(name, radius)
    }

    /// Enables or pauses a dead zone's suppression by name - the zone
    /// stays registered (and persists) but filters nothing while
    /// disabled. Returns `true` when the zone exists.
    pub fn set_dead_zone_enabled(&mut self, name: &DeadZoneName, enabled: bool) -> bool {
        self.dead_zones.set_enabled(name, enabled)
    }

    /// All active dead zones (startup set plus dynamically registered).
    pub fn dead_zones(&self) -> &[DeadZone] {
        &self.dead_zones
    }

    /// The owner a dead zone was registered with (`None` = unowned).
    pub fn dead_zone_owner(&self, name: &DeadZoneName) -> Option<Owner> {
        self.dead_zone_owners.get(name).cloned().flatten()
    }

    /// Applies the ingest filters (edge margin, dead zones) to a touch
    /// list without updating frame counters - the non-live display
    /// path bypasses [`Engine::process`], so it filters separately to
    /// keep suppressed contacts out of training captures.
    pub fn filter_touches(&self, touches: &mut Vec<TouchPoint>) {
        touches.retain(|touch| !self.is_edge_ghost(touch));
        touches.retain(|touch| !self.dead_zones.contains(&touch.pos));
    }

    /// Touches dropped by dead-zone filtering on the last processed
    /// frame.
    pub fn dead_zone_filtered(&self) -> ContactCount {
        self.dead_zone_filtered
    }

    /// Touches dropped by edge-margin filtering on the last processed
    /// frame.
    pub fn edge_filtered(&self) -> ContactCount {
        self.edge_filtered
    }

    /// Active contacts before ingest filtering on the last processed
    /// frame.
    pub fn incoming_contacts(&self) -> ContactCount {
        self.incoming_contacts
    }

    /// Edge margin in millimeters - touches inside are ghost-filtered
    /// at ingest.
    pub fn edge_margin(&self) -> Millimeters {
        self.edge_margin
    }

    /// All active field sets (static plus dynamically registered).
    pub fn field_sets(&self) -> &[FieldSet] {
        self.fields.sets()
    }

    /// Fields currently holding a confirmed (debounced) contact.
    pub fn occupied_field_count(&self) -> FieldCount {
        self.fields.occupied_count().into()
    }

    /// Confirmed-occupied fields of the named set - the per-set
    /// slice of [`Self::occupied_field_count`] for the field-sets
    /// card's occupancy cells.
    pub fn field_set_occupied_count(&self, name: &FieldSetName) -> FieldCount {
        self.fields.occupied_count_of(name).into()
    }

    /// Fields of the named set holding a raw contact right now -
    /// the undebounced slice of [`Self::field_set_occupied_count`]
    /// for the card's occupancy meter so short taps stay visible.
    pub fn field_set_pending_count(&self, name: &FieldSetName) -> FieldCount {
        self.fields.pending_count_of(name).into()
    }

    /// Per-field live counters for the GUI overlay - instantaneous
    /// occupancy, cumulative action totals and last-activity
    /// timestamps across every loaded set's fields.
    pub fn field_cell_stats(&self) -> Vec<FieldCellStats> {
        self.fields.cell_stats()
    }

    /// Total occupancy fields across all loaded sets.
    pub fn field_count(&self) -> FieldCount {
        self.fields.field_count().into()
    }

    /// Active field sets (static plus dynamically registered).
    pub fn field_set_count(&self) -> FieldSetCount {
        self.fields.sets().len().into()
    }

    /// Slots inside fields of `suppress`-enabled sets - merged into the
    /// proxy's suppression set in `--filter` mode.
    pub fn field_suppressed_slots(&self, touches: TouchSet<'_>) -> SlotSet {
        self.fields.suppressed_slots(touches)
    }

    /// Slots inside fields of `passthrough`-policy sets - they bypass
    /// intervention and reach the OS unfiltered; the count feeds the
    /// Sankey's "field direct" flow.
    pub fn field_passthrough_slots(&self, touches: TouchSet<'_>) -> SlotSet {
        self.fields.passthrough_slots(touches)
    }

    /// Slots bound to tracked tangibles - the contacts the filter proxy
    /// suppresses in tangible-suppression modes.
    pub fn bound_slots(&self) -> SlotSet {
        self.tracker.bound_slots()
    }

    /// Sets the edge margin: touches closer than `margin` to the surface
    /// bounds are dropped before matching (ghost contacts reported by some
    /// panels at `x=0`/`y=0` or the max bounds). `0` disables the filter.
    /// Needs a calibration — without mm bounds there is nothing to filter
    /// against.
    /// EMA-smooths every touch position per slot
    /// (`CompletionConfig::smoothing_alpha`). A contact whose tracking ID
    /// changed restarts at its raw position; dead slots are dropped so
    /// stale smoothed state can never leak into a new contact.
    fn smooth_touches(&mut self, touches: &mut [TouchPoint]) {
        self.smoothed.step(self.completion.smoothing_alpha, touches);
    }

    pub fn set_edge_margin(&mut self, margin: Millimeters) {
        self.edge_margin = margin;
        self.matching_dirty = true;
    }

    /// The loaded figure patterns.
    pub fn patterns(&self) -> PatternSet<'_> {
        self.patterns.as_pattern_set()
    }

    /// All currently active touch points.
    pub fn touches(&self) -> Vec<TouchPoint> {
        self.touch_state.active_touches()
    }

    /// Number of currently active touch points.
    pub fn touch_count(&self) -> usize {
        self.touch_state.active_count()
    }

    /// All currently tracked tangibles (EMA-smoothed).
    pub fn tracked(&self) -> TrackedSet<'_> {
        self.tracker.active()
    }

    /// Mutable access to the tracker (e.g. to clear it on mode switch).
    pub fn tracker_mut(&mut self) -> &mut Tracker {
        &mut self.tracker
    }

    /// Finds all pattern matches in a given set of touch points without
    /// touching engine state.
    pub fn find_matches(&self, touches: TouchSet<'_>) -> Vec<PatternMatch> {
        self.patterns().find_matches(touches)
    }

    /// Like [`Self::find_matches`], additionally matching disabled
    /// profiles - the training-card duplicate check treats a disabled
    /// profile as a trained figure, too.
    pub fn find_matches_including_disabled(&self, touches: TouchSet<'_>) -> Vec<PatternMatch> {
        self.patterns().find_matches_including_disabled(touches)
    }

    /// Advances the debounce trackers without a device frame.
    ///
    /// The panel only reports on change: after a lift there is exactly
    /// one frame (TRACKING_ID = -1) and then silence, so a pending
    /// `FieldLifted`/`FieldPlaced`/`TangibleRemoved`/`TangibleAdded`
    /// transition that still lacks its `stability` frames would never
    /// confirm. The device loops call this on their poll-timeout path:
    /// a synthetic `SYN_REPORT` re-runs the pipeline over the unchanged
    /// touch set, so pending transitions complete while the surface is
    /// idle. The frame is returned so loops can also feed it to the
    /// filter proxy - its guarded-mode hold and suppression hysteresis
    /// are frame-driven state machines that starve on a silent device
    /// the same way. Snapshots and metrics stay untouched (an idle
    /// tick is not a device frame).
    pub fn tick(&mut self) -> Option<EngineFrame> {
        self.process_inner(&RawEvent::syn_report(), None)
    }

    /// Feeds one raw event into the engine.
    ///
    /// Returns `Some` with the frame's matches, touches and domain events on
    /// each `SYN_REPORT`, `None` for all other events.
    ///
    /// This is the production path: no candidate diagnostics are emitted and
    /// [`EngineFrame::candidates`] stays empty.
    pub fn process(&mut self, event: &RawEvent) -> Option<EngineFrame> {
        self.process_inner(event, None)
    }

    /// Like [`Engine::process`], additionally collecting a
    /// [`CandidateReport`] for every tested point combination - matched or
    /// rejected - into [`EngineFrame::candidates`].
    ///
    /// Used by the recording pipeline (`--record`); allocation happens only
    /// on this path.
    pub fn process_with_diagnostics(&mut self, event: &RawEvent) -> Option<EngineFrame> {
        self.process_inner(event, Some(&mut Vec::new()))
    }

    fn process_inner(
        &mut self,
        event: &RawEvent,
        mut diagnostics: Option<&mut Vec<CandidateReport>>,
    ) -> Option<EngineFrame> {
        self.touch_state.process(event);
        if !event.is_syn_report() {
            return None;
        }
        let mut touches = self.touch_state.active_touches();
        touches.sort_by_key(|touch| touch.slot);
        self.incoming_contacts = touches.len().into();
        let before_edge = touches.len();
        touches.retain(|touch| !self.is_edge_ghost(touch));
        self.edge_filtered = (before_edge - touches.len()).into();
        let before_dead_zones = touches.len();
        // Per-zone hit attribution for the metrics fold: every
        // contact inside a zone's circle is observed - disabled
        // zones too (their hit history answers "is the ghost still
        // there") - while only `enabled` zones suppress.
        let mut dead_zone_hits = Vec::new();
        for zone in self.dead_zones.iter() {
            for touch in &touches {
                if zone.contains(&touch.pos) {
                    dead_zone_hits.push(DeadZoneHit {
                        zone: zone.name.clone(),
                        contact: touch.clone(),
                        offset: Millimeters::new(zone.center.distance_f64(&touch.pos)),
                        suppressed: zone.enabled,
                    });
                }
            }
        }
        touches.retain(|touch| !self.dead_zones.contains(&touch.pos));
        self.dead_zone_filtered = (before_dead_zones - touches.len()).into();
        self.smooth_touches(&mut touches);
        let now = std::time::Instant::now();
        let spell_matches: Vec<SpellMatched> = self
            .gestures
            .observe_frame(&touches, self.tracker.active().0, now, self.fields.sets())
            .into_iter()
            .collect();
        // Compared before matching (SKIP_UNCHANGED.md): the generic pass
        // is a pure function of the smoothed touch set, so it only runs
        // when it can find something new - changed contacts, a pending
        // spawn still collecting stability frames, or a changed matcher
        // input (`matching_dirty`). `touches_changed` is the exact diff
        // (`TouchPointsUpdated` semantics); the generic gate uses the
        // jitter-tolerant `significantly_changed` against the last
        // evaluated baseline instead.
        let touches_changed = touches != self.prev_touches;

        // Slot affinity (TRACKING_STABILIZATION.md): every tracked
        // tangible re-matches on the slots it owned in the previous
        // frame, before generic matching runs.
        //
        // Pass 1 reserves *all* bound slots first - otherwise an
        // incumbent processed early could complete-claim slots that a
        // later incumbent owns (the claim pool must exclude every
        // tracked tangible's bindings, not just the ones already seen).
        let mut matches = Vec::new();
        let mut reserved = TakenIndices::default();
        for tangible in self.tracker.active() {
            if let Some(slot_set) = self.tracker.slot_set(tangible.id) {
                reserved.extend(
                    touches
                        .iter()
                        .enumerate()
                        .filter(|(_, touch)| slot_set.contains(&touch.slot))
                        .map(|(index, _)| index),
                );
            }
        }
        // SPELLS.md's exclusive spell zones: contacts inside a
        // registered zone reserve the area for gestures and never
        // form NEW matches. The incumbent pass below is unaffected -
        // a tracked tangible may be dragged through the zone.
        let zones: Vec<Region> = self.spell_zones().collect();
        if !zones.is_empty() {
            reserved.extend(
                touches
                    .iter()
                    .enumerate()
                    .filter(|(_, touch)| zones.iter().any(|z| z.contains(&touch.pos)))
                    .map(|(index, _)| index),
            );
        }
        // SPELLS.md's slot tracking: while an episode is armed, its
        // gesture slots leave the matching pool too - a moving finger
        // constellation must not spawn a phantom tangible (covers
        // start-spot and five-finger-tap episodes; exclusive zones
        // already reserve their whole area above).
        let gesture = self.gestures.gesture_slots(now);
        if !gesture.is_empty() {
            reserved.extend(
                touches
                    .iter()
                    .enumerate()
                    .filter(|(_, touch)| gesture.contains(&touch.slot))
                    .map(|(index, _)| index),
            );
        }
        // FIELD_SET_PASSTHROUGH.md: contacts inside `passthrough`-policy
        // field sets flow through the proxy unfiltered and must not
        // form NEW matches - the same exclusion as exclusive spell
        // zones. Occupancy tracking (below) still sees them.
        let passthrough: Vec<&FieldSet> = self
            .fields
            .sets()
            .iter()
            .filter(|set| set.enabled && set.is_passthrough())
            .collect();
        if !passthrough.is_empty() {
            reserved.extend(
                touches
                    .iter()
                    .enumerate()
                    .filter(|(_, touch)| {
                        passthrough.iter().any(|set| {
                            set.fields
                                .iter()
                                .any(|field| set.field_contains(field, touch))
                        })
                    })
                    .map(|(index, _)| index),
            );
        }

        // Pass 2: incumbent re-match on the genuinely matched slots only
        // (`match_set` excludes claimed pins - a wrong claim stays
        // reserved but can never make the incumbent fail to match).
        let touch_set: TouchSet = (&touches).into();
        for tangible in self.tracker.active() {
            let Some(pattern) = self.patterns.by_id(tangible.pattern_id) else {
                continue;
            };
            // Disabled patterns stop confirming their incumbents - the
            // tracker drops the track as with any missed re-match.
            if !pattern.enabled {
                continue;
            }
            let Some(match_set) = self.tracker.match_set(tangible.id) else {
                continue;
            };
            let indices = touch_set.indices_of_slots(match_set);
            let affinity_match = if indices.len() == pattern.num_points {
                pattern.try_exact(indices.as_combination(), touch_set, &self.completion)
            } else if indices.len() + self.completion.max_missing as usize >= pattern.num_points
                && pattern.num_points >= 4
            {
                // Claim pool: every non-reserved touch PLUS this
                // incumbent's own bound-but-unmatched slots - a slot
                // this figure claimed last frame must stay claimable
                // for it (reserving it from others must not unclaim it
                // for its owner, otherwise the binding would oscillate).
                let own_reserved: TakenIndices = self
                    .tracker
                    .slot_set(tangible.id)
                    .map(|slot_set| {
                        touch_set
                            .indices_of_slots(slot_set)
                            .iter()
                            .copied()
                            .collect()
                    })
                    .unwrap_or_default();
                let pool: CandidateIndices = touches
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| !reserved.contains(index) || own_reserved.contains(index))
                    .map(|(index, _)| index)
                    .collect();
                pattern.try_partial(
                    indices.as_combination(),
                    touch_set,
                    &self.completion,
                    pool.as_claim_pool(),
                )
            } else {
                None
            };
            if let Some(pattern_match) = affinity_match {
                matches.push(pattern_match);
            }
        }

        let touches_moved = Self::significantly_changed(&self.generic_touches, &touches);
        // A frame whose contacts are all reserved for incumbent tracks
        // holds no unreserved candidate - the generic pass is provably
        // empty, so movement of a fully-bound set does not re-trigger
        // matching.
        let has_unreserved = touches.len() > reserved.len();
        let ran_generic =
            self.matching_dirty || self.tracker.has_pending() || (touches_moved && has_unreserved);
        let mut candidates_tested = CandidateCount::default();
        if ran_generic {
            let generic: Vec<PatternMatch> = match diagnostics.as_mut() {
                Some(out) => {
                    let generic = self.patterns().find_matches_with_diagnostics(
                        touch_set,
                        &mut **out,
                        &reserved,
                        &self.completion,
                    );
                    candidates_tested = CandidateCount::from(out.len() as u64);
                    generic
                }
                None => {
                    let mut tested = 0usize;
                    let generic = self.patterns().find_matches_excluding_counted(
                        touch_set,
                        &reserved,
                        &self.completion,
                        &mut tested,
                    );
                    candidates_tested = CandidateCount::from(tested as u64);
                    generic
                }
            };
            matches.extend(generic);
            self.generic_touches.clone_from(&touches);
        } else if touches_moved {
            // Skipped frame: keep the gate baseline current so the next
            // frame does not re-diff against a stale snapshot.
            self.generic_touches.clone_from(&touches);
        }
        self.matching_dirty = false;

        let mut events = self
            .tracker
            .update(&matches, touch_set, self.completion.persist);
        events.extend(self.fields.update(touch_set));
        if touches_changed {
            self.prev_touches.clone_from(&touches);
            events.push(EngineEvent::TouchPointsUpdated);
        }
        debug!(
            matches = matches.len(),
            tracked = self.tracker.active().len(),
            "frame processed"
        );
        let field_suppressed = self.fields.suppressed_slots((&touches).into()).len().into();
        let field_passthrough = self
            .fields
            .passthrough_slots((&touches).into())
            .len()
            .into();
        Some(EngineFrame {
            matches,
            touches,
            events,
            candidates: diagnostics.map(std::mem::take).unwrap_or_default(),
            ran_generic,
            candidates_tested,
            incoming: self.incoming_contacts,
            edge_filtered: self.edge_filtered,
            dead_zone_filtered: self.dead_zone_filtered,
            field_suppressed,
            field_passthrough,
            dead_zone_hits,
            spell_matches,
            gesture_slots: self.gestures.gesture_slots(std::time::Instant::now()),
            consumed_slots: self.gestures.take_consumed(),
        })
    }

    /// Jitter-tolerant change detector for the generic gate
    /// (SKIP_UNCHANGED.md): `true` when set sizes, slots, tracking IDs
    /// or any position's movement since `prev` (the last evaluated
    /// baseline, not the last frame) crosses [`GENERIC_MIN_MOVEMENT`].
    /// Comparing against the baseline keeps slow cumulative drift
    /// visible - per-frame noise below the threshold never opens the
    /// gate, a slowly sliding figure re-triggers it once the total
    /// movement passes ε.
    fn significantly_changed(prev: &[TouchPoint], next: &[TouchPoint]) -> bool {
        if prev.len() != next.len() {
            return true;
        }
        prev.iter().zip(next.iter()).any(|(a, b)| {
            a.slot != b.slot
                || a.tracking_id != b.tracking_id
                || a.pos.distance(&b.pos) >= GENERIC_MIN_MOVEMENT
        })
    }

    /// Whether a touch sits inside the configured edge margin — a likely
    /// ghost contact some panels emit at the axis bounds.
    ///
    /// Disabled when the margin is zero or no calibration is loaded (the mm
    /// surface bounds are unknowable then).
    fn is_edge_ghost(&self, touch: &TouchPoint) -> bool {
        let Some(cal) = &self.calibration else {
            return false;
        };
        let margin = self.edge_margin.as_f64();
        if margin <= 0.0 {
            return false;
        }
        let (x0, x1) = (
            cal.x_min.as_f64() / cal.x_res.as_f64(),
            cal.x_max.as_f64() / cal.x_res.as_f64(),
        );
        let (y0, y1) = (
            cal.y_min.as_f64() / cal.y_res.as_f64(),
            cal.y_max.as_f64() / cal.y_res.as_f64(),
        );
        touch.pos.x < x0 + margin
            || touch.pos.x > x1 - margin
            || touch.pos.y < y0 + margin
            || touch.pos.y > y1 - margin
    }
}

#[cfg(test)]
mod tests {
    use super::Engine;
    use crate::EngineEvent;
    use crate::EngineFrame;
    use smearor_commons_geometry::Millimeters;
    use smearor_commons_geometry::Vec2;
    use tangible_objects_model::ABS_MT_POSITION_X;
    use tangible_objects_model::ABS_MT_POSITION_Y;
    use tangible_objects_model::ABS_MT_SLOT;
    use tangible_objects_model::ABS_MT_TRACKING_ID;
    use tangible_objects_model::EventType;
    use tangible_objects_model::Field;
    use tangible_objects_model::FieldPolicy;
    use tangible_objects_model::FieldSet;
    use tangible_objects_model::FrameCount;
    use tangible_objects_model::Owner;
    use tangible_objects_model::PatternId;
    use tangible_objects_model::ProfileFile;
    use tangible_objects_model::RawEvent;
    use tangible_objects_model::Region;
    use tangible_objects_model::RegistrationError;
    use tangible_objects_model::TangiblePattern;
    use tangible_objects_model::TouchPointSlot;

    fn triangle_pattern() -> TangiblePattern {
        let reference = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(50.0, 0.0),
            Vec2::new(0.0, 50.0),
        ];
        TangiblePattern::from_points(1, "triangle", (&reference).into(), 5.0)
    }

    fn contact(engine: &mut Engine, slot: i32, id: i32, x: i32, y: i32) {
        engine.process(&RawEvent::new(EventType::Abs, ABS_MT_SLOT, slot));
        engine.process(&RawEvent::new(EventType::Abs, ABS_MT_TRACKING_ID, id));
        engine.process(&RawEvent::new(EventType::Abs, ABS_MT_POSITION_X, x));
        engine.process(&RawEvent::new(EventType::Abs, ABS_MT_POSITION_Y, y));
    }

    fn syn(engine: &mut Engine) -> Option<EngineFrame> {
        engine.process(&RawEvent::syn_report())
    }

    fn lift(engine: &mut Engine, slot: i32) {
        engine.process(&RawEvent::new(EventType::Abs, ABS_MT_SLOT, slot));
        engine.process(&RawEvent::new(EventType::Abs, ABS_MT_TRACKING_ID, -1));
    }

    #[test]
    fn frame_is_emitted_on_syn_report() {
        let mut engine = Engine::new(vec![]);
        assert!(
            engine
                .process(&RawEvent::new(EventType::Abs, ABS_MT_SLOT, 0))
                .is_none()
        );
        assert!(engine.process(&RawEvent::syn_report()).is_some());
    }

    #[test]
    fn triangle_is_detected_and_tracked() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        contact(&mut engine, 0, 1, 0, 0);
        contact(&mut engine, 1, 2, 50, 0);
        contact(&mut engine, 2, 3, 0, 50);
        let frame = engine.process(&RawEvent::syn_report());

        let frame = frame.expect("frame expected on SYN_REPORT");
        assert_eq!(frame.matches.len(), 1);
        assert_eq!(frame.matches[0].pattern_name.as_str(), "triangle");
        assert!(
            frame
                .events
                .iter()
                .any(|e| matches!(e, EngineEvent::TangibleAdded(_)))
        );
        assert!(
            frame
                .events
                .iter()
                .any(|e| matches!(e, EngineEvent::TouchPointsUpdated))
        );
        assert_eq!(engine.tracked().len(), 1);
    }

    #[test]
    fn process_with_diagnostics_collects_candidates() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        contact(&mut engine, 0, 1, 0, 0);
        contact(&mut engine, 1, 2, 50, 0);
        contact(&mut engine, 2, 3, 0, 50);

        let frame = engine
            .process_with_diagnostics(&RawEvent::syn_report())
            .expect("frame expected on SYN_REPORT");

        assert_eq!(frame.candidates.len(), 1);
        assert!(frame.candidates[0].matched);
        assert_eq!(frame.candidates[0].deviations.len(), 3);
    }

    #[test]
    fn process_leaves_candidates_empty() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        contact(&mut engine, 0, 1, 0, 0);
        contact(&mut engine, 1, 2, 50, 0);
        contact(&mut engine, 2, 3, 0, 50);

        let frame = engine
            .process(&RawEvent::syn_report())
            .expect("frame expected on SYN_REPORT");

        assert!(frame.candidates.is_empty());
    }

    fn big_triangle_pattern() -> TangiblePattern {
        let reference = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(80.0, 0.0),
            Vec2::new(0.0, 80.0),
        ];
        TangiblePattern::from_points(2, "big-triangle", (&reference).into(), 5.0)
    }

    #[test]
    fn bound_slots_are_reserved_for_the_incumbent() {
        // Triangle A (slots 0-2) + big triangle B (slots 3-5). After A
        // loses a pin, its remaining slots stay bound - a new touch in
        // the right spot must NOT re-form the pattern on stolen slots.
        let mut engine = Engine::new(vec![triangle_pattern(), big_triangle_pattern()]);
        contact(&mut engine, 0, 10, 100, 100);
        contact(&mut engine, 1, 11, 150, 100);
        contact(&mut engine, 2, 12, 100, 150);
        contact(&mut engine, 3, 13, 300, 300);
        contact(&mut engine, 4, 14, 380, 300);
        contact(&mut engine, 5, 15, 300, 380);
        syn(&mut engine);
        assert_eq!(engine.tracked().len(), 2);

        // A's slot 2 lifts; a new contact lands where the pin was -
        // geometrically a valid triangle with A's reserved slots.
        lift(&mut engine, 2);
        contact(&mut engine, 6, 16, 100, 150);
        let frame = syn(&mut engine);

        let frame = frame.expect("frame expected");
        // Only B may match - A's remaining slots are reserved.
        assert_eq!(frame.matches.len(), 1);
        assert_eq!(frame.matches[0].pattern_name.as_str(), "big-triangle");
        let indices = &frame.matches[0].touch_indices;
        for &index in indices {
            let slot = frame.touches[index].slot;
            assert!(slot.as_u32() >= 3, "phantom stole an incumbent slot {slot}");
        }
    }

    #[test]
    fn incumbent_rematches_on_its_own_slots() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        contact(&mut engine, 0, 10, 100, 100);
        contact(&mut engine, 1, 11, 150, 100);
        contact(&mut engine, 2, 12, 100, 150);
        contact(&mut engine, 3, 20, 900, 900); // distractor
        syn(&mut engine);
        assert_eq!(engine.tracked().len(), 1);
        let id = engine.tracked()[0].id;

        // A fresh finger appears near the figure's third pin - the
        // incumbent still owns its slots and re-matches; the distractor
        // stays unmatched.
        contact(&mut engine, 4, 21, 105, 150);
        syn(&mut engine);

        assert_eq!(engine.tracked().len(), 1);
        assert_eq!(engine.tracked()[0].id, id);
    }

    #[test]
    fn add_pattern_rejects_colliding_fingerprint() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        // Same geometry as the loaded triangle - collides.
        let colliding = ProfileFile::from_points(
            "clone",
            &[
                Vec2::new(0.0, 0.0),
                Vec2::new(50.0, 0.0),
                Vec2::new(0.0, 50.0),
            ],
            5.0,
        );
        assert!(engine.add_pattern(&colliding, None).is_err());

        // A different geometry registers with a fresh monotonic ID.
        let fresh = ProfileFile::from_points(
            "big",
            &[
                Vec2::new(0.0, 0.0),
                Vec2::new(80.0, 0.0),
                Vec2::new(0.0, 80.0),
            ],
            5.0,
        );
        let id = engine.add_pattern(&fresh, None).expect("register pattern");
        assert_eq!(id, PatternId::new(2)); // triangle took id 1
    }

    #[test]
    fn lookup_profile_reports_identical_collision_and_free() {
        let engine = Engine::new(vec![triangle_pattern()]);

        // Identical geometry - the same profile under a new name.
        let same = ProfileFile::from_points(
            "clone",
            &[
                Vec2::new(0.0, 0.0),
                Vec2::new(50.0, 0.0),
                Vec2::new(0.0, 50.0),
            ],
            5.0,
        );
        let matched = engine
            .lookup_profile(&same)
            .matching
            .expect("identical profile must collide");
        assert_eq!(matched.pattern_id, PatternId::new(1));
        assert_eq!(matched.name.as_str(), "triangle");
        assert!(matched.owner.is_none());
        assert!(matched.identical);

        // Within tolerance but not the same fingerprint - a collision
        // `register` would also reject, flagged non-identical.
        let near = ProfileFile::from_points(
            "near",
            &[
                Vec2::new(0.0, 0.0),
                Vec2::new(50.5, 0.0),
                Vec2::new(0.0, 50.0),
            ],
            5.0,
        );
        let matched = engine
            .lookup_profile(&near)
            .matching
            .expect("near-identical profile must collide");
        assert!(!matched.identical);

        // Outside tolerance - registering would not collide.
        let free = ProfileFile::from_points(
            "big",
            &[
                Vec2::new(0.0, 0.0),
                Vec2::new(80.0, 0.0),
                Vec2::new(0.0, 80.0),
            ],
            5.0,
        );
        assert!(engine.lookup_profile(&free).matching.is_none());
    }

    #[test]
    fn claim_pattern_owns_unowned_profile() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        // Statically loaded profiles have no owner - claimable.
        let claimed = engine
            .claim_pattern(PatternId::new(1), "app".into(), false)
            .expect("claim unowned profile");
        assert_eq!(claimed.pattern_id, PatternId::new(1));
        assert_eq!(claimed.name.as_str(), "triangle");
        assert_eq!(
            engine.pattern_owner(claimed.pattern_id).map(Owner::as_str),
            Some("app")
        );
        // Re-claiming by the same owner is idempotent.
        engine
            .claim_pattern(PatternId::new(1), "app".into(), false)
            .expect("re-claim by same owner");
        // A different owner is rejected.
        assert!(matches!(
            engine.claim_pattern(PatternId::new(1), "other".into(), false),
            Err(RegistrationError::ProfileAlreadyOwned(_, _))
        ));
        // Owner cleanup releases claimed profiles back to owner-less
        // instead of unregistering them - they predate their owner.
        let removed = engine.remove_by_owner(&"app".into());
        assert!(removed.patterns.is_empty());
        assert_eq!(removed.released_patterns.len(), 1);
        assert!(engine.pattern_owner(PatternId::new(1)).is_none());
        assert!(engine.patterns().iter().any(|p| p.id == PatternId::new(1)));
    }

    #[test]
    fn claim_pattern_rejects_unknown_id() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        assert!(matches!(
            engine.claim_pattern(PatternId::new(99), "app".into(), false),
            Err(RegistrationError::PatternNotFound(_))
        ));
    }

    #[test]
    fn release_pattern_clears_the_owner() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        engine
            .claim_pattern(PatternId::new(1), "app".into(), false)
            .expect("claim");
        let released = engine
            .release_pattern(PatternId::new(1), &"app".into(), false)
            .expect("release");
        assert_eq!(released.pattern_id, PatternId::new(1));
        assert_eq!(released.name.as_str(), "triangle");
        assert!(engine.pattern_owner(released.pattern_id).is_none());
        // Releasing again fails - owner-less now.
        assert!(matches!(
            engine.release_pattern(PatternId::new(1), &"app".into(), false),
            Err(RegistrationError::ProfileNotOwnedBy(_, _))
        ));
        // The profile stays registered and matchable.
        assert!(
            engine
                .patterns()
                .iter()
                .any(|p| p.id == released.pattern_id)
        );
    }

    #[test]
    fn release_pattern_rejects_foreign_owner() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        engine
            .claim_pattern(PatternId::new(1), "app".into(), false)
            .expect("claim");
        assert!(matches!(
            engine.release_pattern(PatternId::new(1), &"other".into(), false),
            Err(RegistrationError::ProfileNotOwnedBy(_, _))
        ));
        // The owner is untouched.
        assert_eq!(
            engine.pattern_owner(PatternId::new(1)).map(Owner::as_str),
            Some("app")
        );
    }

    #[test]
    fn claim_and_release_toggle_enabled() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        // Inactive-by-default profile - qdo36's use case.
        engine.set_pattern_enabled(PatternId::new(1), false);
        let claimed = engine
            .claim_pattern(PatternId::new(1), "app".into(), true)
            .expect("claim+enable");
        assert!(claimed.enabled);
        assert!(engine.pattern(PatternId::new(1)).is_some_and(|p| p.enabled));
        let released = engine
            .release_pattern(PatternId::new(1), &"app".into(), true)
            .expect("release+disable");
        assert!(!released.enabled);
        assert!(
            engine
                .pattern(PatternId::new(1))
                .is_some_and(|p| !p.enabled)
        );
    }

    #[test]
    fn owner_cleanup_disables_claim_enabled_profile() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        engine.set_pattern_enabled(PatternId::new(1), false);
        engine
            .claim_pattern(PatternId::new(1), "app".into(), true)
            .expect("claim+enable");
        let removed = engine.remove_by_owner(&"app".into());
        assert_eq!(removed.released_patterns.len(), 1);
        // The claim's activation is reverted - the profile returns
        // to its inactive default once the owner is gone.
        let pattern = engine.pattern(PatternId::new(1)).expect("profile stays");
        assert!(!pattern.enabled);
        assert!(engine.pattern_owner(PatternId::new(1)).is_none());
    }

    #[test]
    fn owner_cleanup_keeps_previously_enabled_profile_enabled() {
        // Claiming an already-enabled profile with `enable` marks
        // nothing to revert - cleanup leaves it enabled.
        let mut engine = Engine::new(vec![triangle_pattern()]);
        engine
            .claim_pattern(PatternId::new(1), "app".into(), true)
            .expect("claim+enable");
        let removed = engine.remove_by_owner(&"app".into());
        assert_eq!(removed.released_patterns.len(), 1);
        assert!(engine.pattern(PatternId::new(1)).is_some_and(|p| p.enabled));
    }

    #[test]
    fn release_without_disable_keeps_enabled_state() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        engine.set_pattern_enabled(PatternId::new(1), false);
        engine
            .claim_pattern(PatternId::new(1), "app".into(), true)
            .expect("claim+enable");
        let released = engine
            .release_pattern(PatternId::new(1), &"app".into(), false)
            .expect("release without disable");
        // Explicitly not requested - the profile stays enabled.
        assert!(released.enabled);
        assert!(engine.pattern(PatternId::new(1)).is_some_and(|p| p.enabled));
    }

    #[test]
    fn unregister_never_reuses_pattern_ids() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        let square = ProfileFile::from_points(
            "big",
            &[
                Vec2::new(0.0, 0.0),
                Vec2::new(80.0, 0.0),
                Vec2::new(0.0, 80.0),
            ],
            5.0,
        );
        let first = engine.add_pattern(&square, None).expect("register pattern");
        assert!(engine.remove_pattern(first));
        // A second registration gets a fresh ID, not the freed one.
        let second = engine
            .add_pattern(&square, None)
            .expect("register pattern again");
        assert!(second.as_u32() > first.as_u32());
    }

    #[test]
    fn update_pattern_keeps_id_and_owner() {
        let mut engine = Engine::new(vec![]);
        let small = ProfileFile::from_points(
            "pawn",
            &[
                Vec2::new(0.0, 0.0),
                Vec2::new(30.0, 0.0),
                Vec2::new(0.0, 30.0),
            ],
            5.0,
        );
        let id = engine
            .add_pattern(&small, Some("chess".into()))
            .expect("register");
        let bigger = ProfileFile::from_points(
            "pawn-v2",
            &[
                Vec2::new(0.0, 0.0),
                Vec2::new(80.0, 0.0),
                Vec2::new(0.0, 80.0),
            ],
            5.0,
        );
        engine.update_pattern(id, &bigger).expect("update");
        assert_eq!(engine.patterns()[0].id, id);
        assert_eq!(engine.patterns()[0].name.as_str(), "pawn-v2");
        assert_eq!(engine.pattern_owner(id).map(Owner::as_str), Some("chess"));
        // Update must not collide with itself.
        assert!(engine.update_pattern(id, &bigger).is_ok());
    }

    #[test]
    fn remove_by_owner_clears_every_registration() {
        let mut engine = Engine::new(vec![]);
        let shape = ProfileFile::from_points(
            "shape",
            &[
                Vec2::new(0.0, 0.0),
                Vec2::new(30.0, 0.0),
                Vec2::new(0.0, 30.0),
            ],
            5.0,
        );
        engine
            .add_pattern(&shape, Some("game".into()))
            .expect("register");
        engine
            .add_field_set(
                FieldSet {
                    name: "grid".into(),
                    window: None,
                    stability: tangible_objects_model::default_stability(),
                    fields: Vec::new(),
                    suppress: false,
                    policy: FieldPolicy::default(),
                    enabled: true,
                },
                Some("game".into()),
            )
            .expect("register field set");
        let removed = engine.remove_by_owner(&"game".into());
        assert_eq!(removed.patterns.len(), 1);
        assert_eq!(removed.field_sets, vec!["grid".into()]);
        assert!(removed.dead_zones.is_empty());
        assert!(removed.spells.is_empty());
        assert!(engine.patterns().is_empty());
        assert!(engine.field_sets().is_empty());
        // Other owners stay untouched.
        engine
            .add_pattern(&shape, Some("other".into()))
            .expect("register");
        let removed = engine.remove_by_owner(&"game".into());
        assert!(removed.patterns.is_empty());
        assert_eq!(engine.patterns().len(), 1);
    }

    fn quad_pattern(id: u32, name: &str) -> TangiblePattern {
        TangiblePattern::from_points(
            id,
            name,
            (&[
                Vec2::new(0.0, 0.0),
                Vec2::new(100.0, 0.0),
                Vec2::new(0.0, 100.0),
                Vec2::new(100.0, 100.0),
            ])
                .into(),
            5.0,
        )
    }

    #[test]
    fn completion_never_claims_another_incumbent() {
        // A's missing-pin prediction lands within claim radius of B's
        // pin - the claim pool must still exclude B's bound slots.
        let mut engine = Engine::new(vec![quad_pattern(1, "a"), quad_pattern(2, "b")]);
        // A square at (100..200): slots 0-3.
        contact(&mut engine, 0, 10, 100, 100);
        contact(&mut engine, 1, 11, 200, 100);
        contact(&mut engine, 2, 12, 100, 200);
        contact(&mut engine, 3, 13, 200, 200);
        // B square next to it; slot 7 sits ~7mm from A's predicted
        // missing pin (200,200) - inside claim radius 10mm.
        contact(&mut engine, 4, 14, 205, 105);
        contact(&mut engine, 5, 15, 305, 105);
        contact(&mut engine, 6, 16, 205, 205);
        contact(&mut engine, 7, 17, 305, 205);
        let frame = syn(&mut engine).expect("frame");
        assert_eq!(engine.tracked().len(), 2);
        assert_eq!(frame.matches.len(), 2);

        lift(&mut engine, 3);
        let frame = syn(&mut engine).expect("frame");

        let match_a = frame
            .matches
            .iter()
            .find(|m| m.pattern_id == PatternId::new(1))
            .expect("a still partially matches");
        // Slot 6 (B's pin at 205,205) must not have been claimed by A.
        let b_pin = frame
            .touches
            .iter()
            .position(|t| t.slot.as_u32() == 6)
            .expect("b pin present");
        assert!(
            !match_a.claimed_indices.contains_touch(b_pin),
            "A must not claim an incumbent-owned slot"
        );
        // B still matches on all four of its slots.
        let match_b = frame
            .matches
            .iter()
            .find(|m| m.pattern_id == PatternId::new(2))
            .expect("b still matches");
        assert_eq!(match_b.all_indices().count(), 4);
    }

    #[test]
    fn incumbent_survives_widened_deviation() {
        // A bound tangible keeps its match when one pin deviates beyond
        // the pattern tolerance but inside `affinity_factor` - motion
        // distortion must not expire a tracked figure.
        let mut engine = Engine::new(vec![triangle_pattern()]);
        contact(&mut engine, 0, 10, 0, 0);
        contact(&mut engine, 1, 11, 50, 0);
        contact(&mut engine, 2, 12, 0, 50);
        syn(&mut engine);
        assert_eq!(engine.tracked().len(), 1);

        // Drag pin 1 out 7mm: deviation 7 > tolerance 5, but score
        // 7/5 = 1.4 <= 2.0 keeps the incumbent match.
        contact(&mut engine, 1, 13, 57, 0);
        let frame = syn(&mut engine).expect("frame");
        assert_eq!(
            frame.matches.len(),
            1,
            "incumbent must survive widened deviation"
        );
        assert_eq!(engine.tracked().len(), 1);

        // With widening disabled the same deviation loses the match.
        let mut engine = Engine::new(vec![triangle_pattern()]);
        let strict = tangible_objects_model::CompletionConfig {
            affinity_factor: 1.0.into(),
            ..Default::default()
        };
        engine.set_completion(strict);
        contact(&mut engine, 0, 20, 0, 0);
        contact(&mut engine, 1, 21, 50, 0);
        contact(&mut engine, 2, 22, 0, 50);
        syn(&mut engine);
        contact(&mut engine, 1, 23, 57, 0);
        let frame = syn(&mut engine).expect("frame");
        assert!(
            frame.matches.is_empty(),
            "strict matching must reject the deviation"
        );
    }

    /// Measures the per-frame cost delta of the fully-bound skip:
    /// `process` on a fully-bound moving frame vs. the same frame
    /// plus one unreserved contact (which still runs generic).
    #[test]
    #[ignore]
    fn bench_fully_bound_skip_cost() {
        use std::time::Instant;

        let mut engine = Engine::new(vec![triangle_pattern()]);
        contact(&mut engine, 0, 1, 0, 0);
        contact(&mut engine, 1, 2, 50, 0);
        contact(&mut engine, 2, 3, 0, 50);
        syn(&mut engine);

        // Fully bound, moving: skip path.
        let mut bound_ns = Vec::new();
        for step in 0..200 {
            let (dx, dy) = (step % 10, step % 7);
            contact(&mut engine, 0, 1, dx, dy);
            contact(&mut engine, 1, 2, 50 + dx, dy);
            contact(&mut engine, 2, 3, dx, 50 + dy);
            let start = Instant::now();
            syn(&mut engine);
            bound_ns.push(start.elapsed().as_nanos());
        }
        bound_ns.sort();
        eprintln!(
            "fully-bound frame (skip): median {} ns, p95 {} ns",
            bound_ns[bound_ns.len() / 2],
            bound_ns[bound_ns.len() * 95 / 100]
        );

        // Same frame plus an unreserved contact: generic path.
        contact(&mut engine, 3, 4, 500, 500);
        syn(&mut engine);
        let mut generic_ns = Vec::new();
        for step in 0..200 {
            let (dx, dy) = (step % 10, step % 7);
            contact(&mut engine, 0, 1, dx, dy);
            contact(&mut engine, 1, 2, 50 + dx, dy);
            contact(&mut engine, 2, 3, dx, 50 + dy);
            contact(&mut engine, 3, 4, 500 + step % 5, 500);
            let start = Instant::now();
            syn(&mut engine);
            generic_ns.push(start.elapsed().as_nanos());
        }
        generic_ns.sort();
        eprintln!(
            "with unreserved (generic): median {} ns, p95 {} ns",
            generic_ns[generic_ns.len() / 2],
            generic_ns[generic_ns.len() * 95 / 100]
        );

        // The pure matching cost on the same touch set.
        let touches = engine.touches();
        let touch_set: tangible_objects_model::TouchSet = (&touches).into();
        let reserved = tangible_objects_model::TakenIndices::default();
        let start = Instant::now();
        let mut tested = 0usize;
        for _ in 0..1000 {
            engine.patterns().find_matches_excluding_counted(
                touch_set,
                &reserved,
                &engine.completion(),
                &mut tested,
            );
        }
        eprintln!(
            "find_matches on 4-touch set, 1 pattern: {} ns/pass, {} candidates",
            start.elapsed().as_nanos() / 1000,
            tested / 1000
        );
    }

    /// Identical contact sets skip the generic pass (SKIP_UNCHANGED.md) -
    /// the gate closes the frame after the set stabilises.
    #[test]
    fn identical_frame_skips_generic_matching() {
        let mut engine = Engine::new(vec![]);
        contact(&mut engine, 0, 1, 100, 100);
        assert!(
            syn(&mut engine).expect("frame").ran_generic,
            "first frame runs generic matching"
        );
        assert!(
            !syn(&mut engine).expect("frame").ran_generic,
            "unchanged contact set skips generic matching"
        );
    }

    /// A frame whose contacts are all bound to incumbent tracks skips
    /// the generic pass - every candidate would draw from an empty
    /// unreserved pool, so the pass is provably fruitless.
    #[test]
    fn fully_bound_frame_skips_generic_matching() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        contact(&mut engine, 0, 1, 0, 0);
        contact(&mut engine, 1, 2, 50, 0);
        contact(&mut engine, 2, 3, 0, 50);
        assert!(syn(&mut engine).expect("frame").ran_generic);

        // All three slots are bound to the tracked triangle now -
        // moving the set is a track-path concern, not a generic one.
        contact(&mut engine, 0, 1, 5, 5);
        contact(&mut engine, 1, 2, 55, 5);
        contact(&mut engine, 2, 3, 5, 55);
        assert!(
            !syn(&mut engine).expect("frame").ran_generic,
            "fully-bound frame must skip generic matching"
        );

        // An unreserved contact reopens the gate.
        contact(&mut engine, 3, 4, 200, 200);
        assert!(
            syn(&mut engine).expect("frame").ran_generic,
            "an unreserved contact must re-run generic matching"
        );
    }

    /// Sub-epsilon jitter keeps the gate closed, but drift past
    /// [`GENERIC_MIN_MOVEMENT`] against the *last evaluated baseline*
    /// reopens it - a slowly sliding figure cannot starve matching.
    #[test]
    fn sub_epsilon_noise_skips_but_cumulative_drift_runs() {
        let mut engine = Engine::new(vec![]);
        contact(&mut engine, 0, 1, 100, 100);
        assert!(syn(&mut engine).expect("frame").ran_generic);
        assert!(!syn(&mut engine).expect("frame").ran_generic);

        // A 1 mm step: smoothed to 0.6 mm of movement - below ε, the
        // gate stays closed.
        contact(&mut engine, 0, 1, 100, 101);
        assert!(
            !syn(&mut engine).expect("frame").ran_generic,
            "a 1 mm step must not reopen the gate"
        );
        // Second 1 mm step: cumulative smoothed drift ~1.4 mm vs the
        // last evaluated baseline - the gate reopens.
        contact(&mut engine, 0, 1, 100, 102);
        assert!(
            syn(&mut engine).expect("frame").ran_generic,
            "cumulative drift beyond ε must run generic matching"
        );
    }

    /// A matching-relevant config change reopens the gate for exactly
    /// one frame - `SetCompletion` semantics on a still board.
    #[test]
    fn matching_dirty_forces_one_generic_pass() {
        let mut engine = Engine::new(vec![]);
        contact(&mut engine, 0, 1, 100, 100);
        syn(&mut engine);
        assert!(!syn(&mut engine).expect("frame").ran_generic);

        engine.set_completion(tangible_objects_model::CompletionConfig::default());
        assert!(
            syn(&mut engine).expect("frame").ran_generic,
            "dirty matcher input must run generic once"
        );
        assert!(
            !syn(&mut engine).expect("frame").ran_generic,
            "dirty flag is consumed by one pass"
        );
    }

    /// A pending partial spawn keeps generic matching alive on
    /// identical frames until its stability run resolves.
    #[test]
    fn pending_spawn_keeps_generic_running() {
        let square = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(40.0, 0.0),
            Vec2::new(40.0, 40.0),
            Vec2::new(0.0, 40.0),
        ];
        let mut pattern = TangiblePattern::from_points(1, "square", (&square).into(), 5.0);
        pattern.spawn_on_partial = true;
        let mut engine = Engine::new(vec![pattern]);
        // Three of the four square corners: a partial spawn starts
        // pending and needs consecutive matched frames to resolve.
        contact(&mut engine, 0, 1, 0, 0);
        contact(&mut engine, 1, 2, 40, 0);
        contact(&mut engine, 2, 3, 40, 40);
        assert!(syn(&mut engine).expect("frame").ran_generic);
        assert!(
            syn(&mut engine).expect("frame").ran_generic,
            "a pending spawn must keep generic matching alive"
        );
        assert!(
            syn(&mut engine).expect("frame").ran_generic,
            "pending stability has not resolved yet"
        );
    }

    /// SYN_DROPPED resync (kernel queue overflow): the synthesized
    /// authoritative batch reconciles touch_state - contacts absent
    /// from the kernel state vanish at frame end.
    #[test]
    fn syn_dropped_resync_reconciles_touch_state() {
        let mut engine = Engine::new(vec![]);
        contact(&mut engine, 0, 100, 10, 10);
        contact(&mut engine, 1, 101, 20, 20);
        contact(&mut engine, 2, 102, 30, 30);
        syn(&mut engine);
        assert_eq!(engine.touch_count(), 3);

        // Kernel truth after the drop: only slot 1 survives.
        engine.process(&RawEvent::syn_dropped());
        contact(&mut engine, 1, 101, 20, 20);
        let frame = syn(&mut engine).expect("frame");
        assert_eq!(frame.touches.len(), 1);
        assert_eq!(frame.touches[0].slot, TouchPointSlot::new(1));
    }

    /// FIELD_SET_PASSTHROUGH: contacts inside a `passthrough`-policy
    /// field set are reserved like spell-zone contacts - they never
    /// form new matches - while occupancy tracking still sees them
    /// (the `FieldTracker` is policy-independent).
    #[test]
    fn passthrough_slots_do_not_match_but_occupy() {
        let mut engine = Engine::new(vec![triangle_pattern()]);
        engine.set_fields(vec![FieldSet {
            name: "board".into(),
            window: None,
            stability: FrameCount::new(2),
            suppress: false,
            policy: FieldPolicy::Passthrough,
            enabled: true,
            fields: vec![Field {
                name: "a1".into(),
                shape: Region {
                    x_min: Millimeters::new(-1000.0),
                    y_min: Millimeters::new(-1000.0),
                    x_max: Millimeters::new(1000.0),
                    y_max: Millimeters::new(1000.0),
                }
                .into(),
            }],
        }]);
        // The triangle constellation lands inside the passthrough
        // field - reserved, so it never matches.
        contact(&mut engine, 0, 1, 0, 0);
        contact(&mut engine, 1, 2, 50, 0);
        contact(&mut engine, 2, 3, 0, 50);
        let frame = syn(&mut engine).expect("frame");
        assert!(frame.matches.is_empty());
        assert!(
            !frame
                .events
                .iter()
                .any(|e| matches!(e, EngineEvent::TangibleAdded(_)))
        );
        // Second stable frame: the occupancy debounce commits -
        // passthrough contacts still produce field events.
        let frame = syn(&mut engine).expect("frame");
        assert!(frame.matches.is_empty());
        assert!(
            frame
                .events
                .iter()
                .any(|e| matches!(e, EngineEvent::FieldPlaced { .. }))
        );
    }

    /// Lifting the last contact produces exactly one device frame
    /// (TRACKING_ID = -1) before the panel goes silent - the pending
    /// `FieldLifted` transition (stability = 2) would never confirm
    /// without an idle tick.
    #[test]
    fn idle_tick_confirms_pending_field_lift() {
        let mut engine = Engine::new(vec![]);
        engine.set_fields(vec![FieldSet {
            name: "grid".into(),
            window: None,
            stability: FrameCount::new(2),
            fields: vec![Field {
                name: "a1".into(),
                shape: Region {
                    x_min: Millimeters::new(0.0),
                    y_min: Millimeters::new(0.0),
                    x_max: Millimeters::new(100.0),
                    y_max: Millimeters::new(100.0),
                }
                .into(),
            }],
            suppress: false,
            policy: FieldPolicy::default(),
            enabled: true,
        }]);
        contact(&mut engine, 0, 1, 50, 50);
        syn(&mut engine);
        let frame = syn(&mut engine).expect("frame");
        assert!(
            frame
                .events
                .iter()
                .any(|e| matches!(e, EngineEvent::FieldPlaced { .. }))
        );

        lift(&mut engine, 0);
        let frame = syn(&mut engine).expect("frame");
        assert!(
            !frame
                .events
                .iter()
                .any(|e| matches!(e, EngineEvent::FieldLifted { .. }))
        );

        let frame = engine.tick().expect("tick frame");
        assert!(
            frame
                .events
                .iter()
                .any(|e| matches!(e, EngineEvent::FieldLifted { .. }))
        );
    }
}
