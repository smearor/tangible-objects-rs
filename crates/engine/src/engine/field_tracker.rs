use std::collections::BTreeSet;
use std::time::Instant;

use tangible_objects_model::ContactCount;
use tangible_objects_model::FieldPolicy;
use tangible_objects_model::FieldSet;
use tangible_objects_model::FieldSetName;
use tangible_objects_model::FrameCount;
use tangible_objects_model::SlotSet;
use tangible_objects_model::TouchPointSlot;
use tangible_objects_model::TouchSet;

use tracing::warn;

use super::CellState;
use super::EngineEvent;
use super::FieldCellStats;

/// Occupancy tracker for [`FieldSet`]s.
///
/// Evaluates every frame's touches against the fields and emits
/// `FieldPlaced`/`FieldLifted`/`FieldCountChanged` events once a count
/// transition survived the set's `stability` frame budget - symmetric
/// debouncing for place and lift (SINGLE_CONTACT_FIELD.md).
pub struct FieldTracker {
    /// Loaded field sets (already disjoint-validated).
    sets: Vec<FieldSet>,
    /// Cell states parallel to `sets`/`fields`.
    states: Vec<Vec<CellState>>,
}

impl FieldTracker {
    /// Creates a tracker without any field sets.
    pub fn new() -> Self {
        Self {
            sets: Vec::new(),
            states: Vec::new(),
        }
    }

    /// Replaces the field sets; sets with overlapping fields or invalid
    /// shapes are rejected.
    pub fn set_fields(&mut self, sets: Vec<FieldSet>) {
        let accepted: Vec<FieldSet> = sets
            .into_iter()
            .map(|mut set| {
                if set.has_policy_conflict() {
                    warn!(set = %set.name, "field set combines policy=passthrough with suppress=true - passthrough wins, suppress cleared");
                    set.normalize_policy();
                }
                set
            })
            .filter(|set| {
                if !set.is_disjoint() {
                    warn!(set = %set.name, "field set has overlapping fields - rejected");
                    return false;
                }
                if !set.is_valid() {
                    warn!(set = %set.name, field = %set.invalid_shape_field().map(|name| name.as_str().to_string()).unwrap_or_default(), "field set has an invalid field shape - rejected");
                    return false;
                }
                true
            })
            .collect();
        self.states = accepted
            .iter()
            .map(|set| vec![CellState::default(); set.fields.len()])
            .collect();
        self.sets = accepted;
    }

    /// Whether any field sets are loaded.
    pub fn has_sets(&self) -> bool {
        !self.sets.is_empty()
    }

    /// Fields currently holding a confirmed contact (debounced
    /// `stable_count > 0`) - feeds the status line's occupancy count.
    pub fn occupied_count(&self) -> usize {
        self.states
            .iter()
            .flat_map(|cells| cells.iter())
            .filter(|cell| !cell.stable_count.is_zero())
            .count()
    }

    /// Confirmed-occupied fields of the named set - the per-set
    /// slice of [`Self::occupied_count`]. `0` when no set with
    /// `name` is registered.
    pub fn occupied_count_of(&self, name: &FieldSetName) -> usize {
        let Some(index) = self.sets.iter().position(|set| set.name == *name) else {
            return 0;
        };
        self.states[index]
            .iter()
            .filter(|cell| !cell.stable_count.is_zero())
            .count()
    }

    /// Fields of the named set holding a raw contact right now -
    /// the undebounced slice of [`Self::occupied_count_of`] for the
    /// card's meter so short taps stay visible. `0` when no set
    /// with `name` is registered.
    pub fn pending_count_of(&self, name: &FieldSetName) -> usize {
        let Some(index) = self.sets.iter().position(|set| set.name == *name) else {
            return 0;
        };
        self.states[index]
            .iter()
            .filter(|cell| !cell.pending_count.is_zero())
            .count()
    }

    /// Per-field live counters for the GUI overlay: instantaneous
    /// occupancy, cumulative action totals and last-activity
    /// timestamps across every loaded set's fields.
    pub fn cell_stats(&self) -> Vec<FieldCellStats> {
        self.sets
            .iter()
            .zip(self.states.iter())
            .flat_map(|(set, cells)| {
                set.fields
                    .iter()
                    .zip(cells.iter())
                    .map(|(field, cell)| FieldCellStats {
                        set: set.name.clone(),
                        field: field.name.clone(),
                        pending: cell.pending_count,
                        forwarded_total: cell.forwarded_total,
                        suppressed_total: cell.suppressed_total,
                        last_occupied: cell.last_occupied,
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Total field count across all loaded sets.
    pub fn field_count(&self) -> usize {
        self.sets.iter().map(|set| set.fields.len()).sum()
    }

    /// The loaded field sets.
    pub fn sets(&self) -> &[FieldSet] {
        &self.sets
    }

    /// Adds one field set at runtime (dynamic registration). The caller
    /// validates disjointness and name uniqueness; the set's cell states
    /// start empty.
    pub fn add_set(&mut self, set: FieldSet) {
        self.states
            .push(vec![CellState::default(); set.fields.len()]);
        self.sets.push(set);
    }

    /// Removes a field set by name. Returns `true` when removed.
    pub fn remove_set(&mut self, name: &FieldSetName) -> bool {
        let Some(index) = self.sets.iter().position(|set| set.name == *name) else {
            return false;
        };
        self.sets.remove(index);
        self.states.remove(index);
        true
    }

    /// Renames a field set - the name is the set's identity, so the
    /// caller re-keys its owner record with it. The cell states stay
    /// untouched (index-parallel). Returns `false` when no set with
    /// `name` is registered; the caller rejects name collisions.
    pub fn rename_set(&mut self, name: &FieldSetName, new_name: FieldSetName) -> bool {
        let Some(index) = self.sets.iter().position(|set| set.name == *name) else {
            return false;
        };
        self.sets[index].name = new_name;
        true
    }

    /// Changes a set's contact handling (`SetFieldSetPolicy` command) -
    /// the [`FieldPolicy`][tangible_objects_model::FieldPolicy] plus
    /// the `suppress` flag under it, normalized the way registration
    /// does (`passthrough` wins over `suppress = true`). Returns
    /// `false` when no set with `name` is registered.
    pub fn set_policy(&mut self, name: &FieldSetName, policy: FieldPolicy, suppress: bool) -> bool {
        let Some(index) = self.sets.iter().position(|set| set.name == *name) else {
            return false;
        };
        let set = &mut self.sets[index];
        set.policy = policy;
        set.suppress = suppress;
        if set.has_policy_conflict() {
            warn!(set = %set.name, "field set policy=passthrough conflicts with suppress=true - passthrough wins, suppress cleared");
            set.normalize_policy();
        }
        true
    }

    /// Slots whose touches sit inside a field of a `suppress`-enabled
    /// set - merged into the proxy's suppression set so marker contacts
    /// never reach the OS (SINGLE_CONTACT_FIELD.md).
    ///
    /// Suppression is immediate, not debounced: a marker contact is
    /// withheld from the very first frame it appears inside a field.
    /// Disabled sets (`SetFieldSetEnabled`) suppress nothing.
    pub fn suppressed_slots(&self, touches: TouchSet<'_>) -> SlotSet {
        touches
            .iter()
            .filter(|touch| {
                self.sets.iter().any(|set| {
                    set.enabled
                        && set.suppress
                        && set
                            .fields
                            .iter()
                            .any(|field| set.field_contains(field, touch))
                })
            })
            .map(|touch| touch.slot)
            .collect()
    }

    /// Slots whose touches sit inside a field of a
    /// `passthrough`-policy set - they bypass intervention and
    /// reach the OS unfiltered (FIELD_SET_PASSTHROUGH.md), so this
    /// is attribution, not suppression: the Sankey's "field direct"
    /// flow counts them. Disabled sets passthrough nothing.
    pub fn passthrough_slots(&self, touches: TouchSet<'_>) -> SlotSet {
        touches
            .iter()
            .filter(|touch| {
                self.sets.iter().any(|set| {
                    set.enabled
                        && set.is_passthrough()
                        && set
                            .fields
                            .iter()
                            .any(|field| set.field_contains(field, touch))
                })
            })
            .map(|touch| touch.slot)
            .collect()
    }

    /// Enables or disables a set (`SetFieldSetEnabled` command).
    /// Disabling resets the set's debounce cells - no stale occupancy
    /// survives a re-enable. Returns `false` when no set with `name`
    /// is registered.
    pub fn set_enabled(&mut self, name: &FieldSetName, enabled: bool) -> bool {
        let Some(index) = self.sets.iter().position(|set| &set.name == name) else {
            return false;
        };
        self.sets[index].enabled = enabled;
        if !enabled {
            for cell in &mut self.states[index] {
                *cell = CellState::default();
            }
        }
        true
    }

    /// Evaluates a frame's touches against all fields and returns the
    /// debounced occupancy events.
    pub fn update(&mut self, touches: TouchSet<'_>) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        for (set, cells) in self.sets.iter().zip(self.states.iter_mut()) {
            // Disabled sets hold no occupancy - their cells were reset
            // by `set_enabled` and stay inert until re-enabled.
            if !set.enabled {
                continue;
            }
            for (field, cell) in set.fields.iter().zip(cells.iter_mut()) {
                let inside: BTreeSet<TouchPointSlot> = touches
                    .iter()
                    .filter(|touch| set.field_contains(field, touch))
                    .map(|touch| touch.slot)
                    .collect();
                let raw = ContactCount::from(inside.len());
                // Contacts crossing the field's boundary count toward
                // what the set does with them: suppressed ones toward
                // `suppressed_total`, the rest toward `forwarded_total`.
                let entered = inside.difference(&cell.inside_slots).count() as u32;
                if entered > 0 {
                    if set.suppress {
                        cell.suppressed_total =
                            ContactCount::new(cell.suppressed_total.as_u32() + entered);
                    } else {
                        cell.forwarded_total =
                            ContactCount::new(cell.forwarded_total.as_u32() + entered);
                    }
                }
                cell.inside_slots = inside;
                if !raw.is_zero() {
                    cell.last_occupied = Some(Instant::now());
                }

                if raw == cell.pending_count {
                    cell.run_length += 1;
                } else {
                    cell.pending_count = raw;
                    cell.run_length = FrameCount::new(1);
                }
                if cell.run_length < set.stability || cell.pending_count == cell.stable_count {
                    continue;
                }

                let was_occupied = !cell.stable_count.is_zero();
                let is_occupied = !cell.pending_count.is_zero();
                cell.stable_count = cell.pending_count;
                if is_occupied && !was_occupied {
                    events.push(EngineEvent::FieldPlaced {
                        set: set.name.clone(),
                        field: field.name.clone(),
                    });
                } else if !is_occupied && was_occupied {
                    events.push(EngineEvent::FieldLifted {
                        set: set.name.clone(),
                        field: field.name.clone(),
                    });
                }
                events.push(EngineEvent::FieldCountChanged {
                    set: set.name.clone(),
                    field: field.name.clone(),
                    count: cell.stable_count,
                });
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::FieldTracker;
    use crate::EngineEvent;
    use smearor_commons_geometry::Millimeters;
    use smearor_commons_geometry::Vec2;
    use tangible_objects_model::Field;
    use tangible_objects_model::FieldPolicy;
    use tangible_objects_model::FieldSet;
    use tangible_objects_model::FrameCount;
    use tangible_objects_model::Region;
    use tangible_objects_model::TouchPoint;
    use tangible_objects_model::TouchPointSlot;
    use tangible_objects_model::TrackingId;

    fn touch(slot: u32, x: f64, y: f64) -> TouchPoint {
        TouchPoint {
            slot: TouchPointSlot::new(slot),
            tracking_id: TrackingId::new(0),
            pos: Vec2::new(x, y),
        }
    }

    fn set() -> FieldSet {
        FieldSet {
            name: "board".into(),
            window: None,
            stability: FrameCount::new(2),
            suppress: false,
            policy: FieldPolicy::default(),
            enabled: true,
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
        }
    }

    fn event_names(events: &[EngineEvent]) -> HashSet<&'static str> {
        events
            .iter()
            .map(|e| match e {
                EngineEvent::FieldPlaced { .. } => "placed",
                EngineEvent::FieldLifted { .. } => "lifted",
                EngineEvent::FieldCountChanged { .. } => "count",
                _ => "other",
            })
            .collect()
    }

    #[test]
    fn placed_after_stability_frames() {
        let mut tracker = FieldTracker::new();
        tracker.set_fields(vec![set()]);

        // First frame with a contact: still debouncing.
        let events = tracker.update((&[touch(0, 50.0, 50.0)]).into());
        assert!(event_names(&events).is_empty());
        // Second consecutive frame: placed fires.
        let events = tracker.update((&[touch(0, 50.0, 50.0)]).into());
        assert!(event_names(&events).contains("placed"));
    }

    #[test]
    fn single_frame_dropout_keeps_occupancy() {
        let mut tracker = FieldTracker::new();
        tracker.set_fields(vec![set()]);
        tracker.update((&[touch(0, 50.0, 50.0)]).into());
        tracker.update((&[touch(0, 50.0, 50.0)]).into()); // placed

        // One empty frame - not enough to lift.
        let events = tracker.update((&[]).into());
        assert!(!event_names(&events).contains("lifted"));
        // Second empty frame: lifted fires.
        let events = tracker.update((&[]).into());
        assert!(event_names(&events).contains("lifted"));
    }

    #[test]
    fn count_transitions_are_reported() {
        let mut tracker = FieldTracker::new();
        tracker.set_fields(vec![set()]);
        let two = [touch(0, 50.0, 50.0), touch(1, 60.0, 60.0)];
        tracker.update((&two).into());
        let events = tracker.update((&two).into());
        assert!(events.iter().any(|e| matches!(
            e,
            EngineEvent::FieldCountChanged { count, .. } if count.as_u32() == 2
        )));
    }

    #[test]
    fn touches_outside_fields_are_ignored() {
        let mut tracker = FieldTracker::new();
        tracker.set_fields(vec![set()]);
        let events = tracker.update((&[touch(0, 500.0, 500.0)]).into());
        assert!(events.is_empty());
        let events = tracker.update((&[touch(0, 500.0, 500.0)]).into());
        assert!(events.is_empty());
    }
}
