//! The render model shared between the device thread (writer) and the
//! GTK main loop (reader) - the GUI's entire cross-thread contract.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::Hash;
use std::hash::Hasher;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Instant;

use tangible_objects_engine::FieldCellStats;
use tangible_objects_engine::LegacyMode;
use tangible_objects_model::CompletionConfig;
use tangible_objects_runtime::ControlCommand;

use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::RotationRad;
use smearor_commons_geometry::Vec2;
use tangible_objects_model::Calibration;
use tangible_objects_model::CardFootprint;
use tangible_objects_model::ContactCount;
use tangible_objects_model::DeadZone;
use tangible_objects_model::DeadZoneName;
use tangible_objects_model::DeviceInfo;
use tangible_objects_model::DisplayRotation;
use tangible_objects_model::FieldCount;
use tangible_objects_model::FieldSet;
use tangible_objects_model::FieldSetCount;
use tangible_objects_model::FilterMode;
use tangible_objects_model::InputRegionDiagnostics;
use tangible_objects_model::PatternId;
use tangible_objects_model::PatternMatch;
use tangible_objects_model::PatternName;
use tangible_objects_model::ProfileInfo;
use tangible_objects_model::SeatSession;
use tangible_objects_model::SessionMetrics;
use tangible_objects_model::SlotSet;
use tangible_objects_model::Spell;
use tangible_objects_model::SpellCandidate;
use tangible_objects_model::SpellDiagnostics;
use tangible_objects_model::SpellMatched;
use tangible_objects_model::TangibleId;
use tangible_objects_model::TangibleRenderMode;
use tangible_objects_model::TouchPoint;
use tangible_objects_model::TouchPointSlot;
use tangible_objects_model::TrackedTangible;
use tangible_objects_runtime::EngineHandle;

use crate::BackgroundAlpha;
use crate::GuiOptions;
use crate::calibration_source::CalibrationSource;
use crate::evdev_thread::STABLE_THRESHOLD;
use crate::field_set_row::FieldSetRow;
use crate::gui_mode::GuiMode;
use crate::pattern_style::PatternStyle;
use crate::spell_row::SpellRow;

/// Snapshot the draw functions consume - written by the device thread
/// once per `SYN_REPORT` frame, read by the ~30 fps GTK timer.
pub struct SharedState {
    /// Active touch points.
    pub touches: Vec<TouchPoint>,
    /// Active contacts before ingest filtering (edge margin and dead
    /// zones) - `touches` holds the filtered set, so the dead-zone
    /// overlay's active indicator reads the suppressed positions here.
    pub unfiltered_touches: Vec<TouchPoint>,
    /// Raw pattern matches of the last frame (live view).
    pub matches: Vec<PatternMatch>,
    /// Currently tracked tangibles (pending flags render dimmed).
    pub tracked: Vec<TrackedTangible>,
    /// Effective axis calibration (mm conversion for the canvas scale).
    pub calibration: Option<Calibration>,
    /// Where the active calibration came from (device vs profile
    /// override) - `None` while uncalibrated.
    pub calibration_source: Option<CalibrationSource>,
    /// Accumulated session counters (Metrics card).
    pub metrics: SessionMetrics,
    /// Consecutive frames the contact set held the same size.
    pub stable_frames: u32,
    /// Contact set stable long enough for profile capture.
    pub stable: bool,
    /// Name of the registered profile the current contact set already
    /// matches - `Some` only in non-live modes, so the training card
    /// can warn about double captures.
    pub training_match: Option<PatternName>,
    /// Live vs. training visualization.
    pub mode: GuiMode,
    /// Device-open failure shown instead of the surface.
    pub device_error: Option<String>,
    /// Reported input-device identity + raw axis ranges (device card).
    pub device_info: Option<DeviceInfo>,
    /// User-facing message pushed via an interface (`ShowMessage`).
    pub message: Option<String>,
    /// Whether the window should be shown (`SetGuiVisible`).
    pub visible: bool,
    /// Display rotation the mm→px mapping applies (`--display-rotation`)
    /// - the evdev stream always speaks the panel's native frame.
    pub rotation: DisplayRotation,
    /// Canvas size in pixels - the draw callback writes it every
    /// frame; `filter_card_touches` needs it to map mm contacts onto
    /// card footprints.
    pub canvas_size: Vec2<Pixels>,
    /// Visible card hit areas in board-layer pixels - the passthrough
    /// tick re-collects them on every region rebuild, whether the
    /// input-region sync runs or not.
    /// Touches landing inside a card are GUI interactions and get
    /// filtered out of `touches` (a card tap must not disturb the
    /// training stability window).
    pub card_footprints: Vec<CardFootprint>,
    /// Slots whose touch-down landed inside a card footprint - GTK
    /// gestures capture the sequence, so the whole contact stays
    /// GUI-consumed even when the pointer drifts off the card's
    /// (100 ms-ticked, lagging) footprint during a drag.
    pub card_grabs: HashSet<TouchPointSlot>,
    /// Slots already evaluated for card-grab binding on their first
    /// frame - a canvas-start touch stays a surface contact even
    /// when it later drifts onto a card (GTK focus-grab semantics).
    pub card_evaluated: HashSet<TouchPointSlot>,
    /// Canvas background opacity (`--background-alpha`, the alpha
    /// toggle and `SetBackgroundAlpha` commands).
    pub background_alpha: BackgroundAlpha,
    /// Alpha change requested by the control-bar toggle - the device
    /// thread drains it into the runtime (`SetBackgroundAlpha`
    /// semantics) so the interface-visible state stays authoritative.
    pub background_alpha_request: Option<BackgroundAlpha>,
    /// Registered dead zones - the ring cards' data set.
    pub dead_zones: Vec<DeadZone>,
    /// Whether the dead-zone ring cards are shown
    /// (`SetDeadZonesVisible`/`--dead-zones-visible`) - the master
    /// switch gating the ring visibility formula.
    pub dead_zones_visible: bool,
    /// Spell-gesture overlay visible (`SetSpellsVisible`, SPELLS.md).
    pub spells_visible: bool,
    /// Live gesture trajectories per slot - debug polylines for the
    /// spell overlay.
    pub trajectories: Vec<Vec<Vec2<Millimeters>>>,
    /// Most recent spell match and when it fired - the match flash.
    pub last_spell: Option<(SpellMatched, Instant)>,
    /// Match evaluation of the last dispatched gesture episode -
    /// per-stroke Fréchet scores vs the spell's corridor plus the
    /// finger assignment (SPELLS.md's debug view). Retained for near
    /// misses so a rejected gesture shows how far it was off.
    pub spell_diagnostics: Option<SpellDiagnostics>,
    /// Repetitions an active spell training has captured - `None`
    /// while no `TrainSpell` session is armed (SPELLS.md's
    /// learn-by-repetition progress for the spell-training card).
    pub spell_training_progress: Option<(usize, usize)>,
    /// Contacts dropped by dead-zone filtering on the last frame.
    pub dead_zone_filtered: ContactCount,
    /// Contacts withheld by `suppress`-enabled field sets on the
    /// last frame.
    pub field_suppressed: ContactCount,
    /// Contacts inside fields of `passthrough`-policy sets on the
    /// last frame - they reach the OS unfiltered; the Sankey's
    /// "field direct" flow counts them.
    pub field_passthrough: ContactCount,
    /// Slots gesture detection holds open on the last frame.
    pub gesture_slots: SlotSet,
    /// Slots gesture detection consumed on the last frame.
    pub consumed_slots: SlotSet,
    /// Registered field sets (snapshot `field_sets` count).
    pub field_set_count: FieldSetCount,
    /// Occupancy fields across all field sets.
    pub field_count: FieldCount,
    /// Fields currently occupied.
    pub occupied_fields: FieldCount,
    /// Edge margin in millimeters - the ingest-filtered strip at the
    /// surface edges.
    pub edge_margin: Millimeters,
    /// Whether the edge-margin overlay is drawn
    /// (`SetEdgeMarginVisible`/`--edge-margin-visible`).
    pub edge_margin_visible: bool,
    /// Whether the field-set overlay is drawn
    /// (`SetFieldsVisible`/`--fields-visible`).
    pub fields_visible: bool,
    /// Registered field sets - the overlay data set.
    pub field_sets: Vec<FieldSet>,
    /// Display rows of the registered field sets (name, owner,
    /// enabled, field count) - the field-sets card's data.
    pub field_set_rows: Vec<FieldSetRow>,
    /// Per-field live counters - instantaneous occupancy, cumulative
    /// handled-contact totals and last-activity timestamps; the
    /// overlay's highlight/afterglow and center counters read this.
    pub field_cells: Vec<FieldCellStats>,
    /// Field sets the card's per-row Pos toggle force-opened - the
    /// `wanted` side of the dead-zone ring's visibility formula:
    /// a set's fields draw when
    /// `(fields_visible || wanted) && !hidden`.
    pub field_set_wanted: HashSet<String>,
    /// Field sets the card's per-row Pos toggle explicitly closed -
    /// wins over both the `fields_visible` master and
    /// `field_set_wanted`. Both sets survive master cycles, so the
    /// visualization switch restores exactly the previous state.
    pub field_set_hidden: HashSet<String>,
    /// Registered spells - the gesture templates.
    pub spells: Vec<Spell>,
    /// Display rows of the registered spells (name, owner, enabled,
    /// gesture shape) - the spells card's data.
    pub spell_rows: Vec<SpellRow>,
    /// Spells whose positioning marker is on (spells card's per-row
    /// crosshair toggle) - `draw_spell_markers` sketches their arming
    /// region and template strokes on the surface.
    pub spell_markers: HashSet<String>,
    /// Spells still "in the race" of the in-progress gesture
    /// episode - the spells overlay's candidate readout.
    pub spell_candidates: Vec<SpellCandidate>,
    /// Loaded and dynamically registered figure profiles - the
    /// profiles card's data (positions come from `tracked`).
    pub profiles: Vec<ProfileInfo>,
    /// Whether the ruler overlay is drawn
    /// (`SetRulerVisible`/`--ruler-visible`).
    pub ruler_visible: bool,
    /// Whether the grid overlay is drawn
    /// (`SetGridVisible`/`--grid-visible`).
    pub grid_visible: bool,
    /// Whether the positions overlay is drawn
    /// (`SetPositionsVisible`/`--positions-visible`).
    pub positions_visible: bool,
    /// Whether the seat positioning ring cards are shown
    /// (`SetSeatsVisible`/`--seats-visible`,
    /// TANGIBLE_OBJECTS_TABLE_TOP_SEAT.md) - the master switch
    /// gating the ring visibility formula.
    pub seats_visible: bool,
    /// Claimed seat sessions with their rosters - the positioning
    /// rings' and seats card's data.
    pub seat_sessions: Vec<SeatSession>,
    /// Whether touches pass through to the desktop except on GUI
    /// elements (`SetTouchPassthrough`/`--touch-passthrough`).
    pub touch_passthrough: bool,
    /// The passthrough input region as last applied to the surface -
    /// written by the region-sync timer, forwarded into the engine
    /// snapshot so interfaces (`input_region_diagnostics`) can compare
    /// footprints against rendered cards.
    pub input_region_diagnostics: InputRegionDiagnostics,
    /// Events observed by the window-level probe (capture-phase
    /// `EventControllerLegacy`), counted by event-type name. A tap on
    /// a card that increments nothing never reached the surface - the
    /// applied input region then differs from the diagnosed one.
    pub event_counts: BTreeMap<String, u64>,
    /// Surface-space position of the most recent probed touch or
    /// button event.
    pub last_event_position: Option<Vec2<Pixels>>,
    /// Selected suppression policy (`SetFilterMode` command +
    /// `--filter-mode` start value) - display state.
    pub filter_mode: FilterMode,
    /// Active missing-pin completion config (Parameters card).
    pub completion: CompletionConfig,
    /// Legacy single-touch event policy (Parameters card).
    pub legacy_mode: LegacyMode,
    /// Filter pipeline stability frames, `0` until a `SetFilterMode`
    /// command carries `stability` (Parameters card).
    pub filter_stability: u64,
    /// Draws the bounding box of every matched figure - debugging aid
    /// (GUI-local toggle, Parameters card).
    pub profile_bounds_visible: bool,
    /// Which layers the live view draws per matched tangible
    /// (GUI-local toggle on the visualization card).
    pub render_mode: TangibleRenderMode,
    /// Draws the complete-graph edges between a matched figure's
    /// contacts (GUI-local toggle, Profiles card).
    pub vertices_visible: bool,
    /// Draws the 0° orientation wedge of every matched figure
    /// (GUI-local toggle, Profiles card).
    pub rotation_marker_visible: bool,
    /// Declared profile styles (color/shape) keyed like
    /// `engine.patterns()` - the draw loop colors figures and outlines
    /// physical shapes from it.
    pub pattern_styles: Vec<PatternStyle>,
    /// Active contacts before ingest filtering on the last frame.
    pub incoming_contacts: ContactCount,
    /// Touches dropped by edge-margin filtering on the last frame.
    pub edge_filtered: ContactCount,
    /// Touches the filter proxy would suppress under the current
    /// `filter_mode` (tangible-bound slots, `suppress` fields, or all
    /// contacts in `TangiblesOnly`) - virtual count, the GUI has no
    /// proxy.
    pub mode_suppressed: ContactCount,
    /// Touches the filter proxy would forward - `touches` minus
    /// `mode_suppressed`. Virtual count in `--gui` mode.
    pub forwarded: ContactCount,
    /// Command channel handle - the control-bar buttons issue the
    /// same `ControlCommand`s the interfaces do.
    pub command_handle: Option<EngineHandle>,
    /// Cache for [`SharedState::hot_signature`] - refreshed by the
    /// writer once per frame via `refresh_hot_signature`.
    hot_signature_cache: u64,
    /// Last emitted position per signature channel - the Schmitt
    /// anchor for [`Self::emit_position`], rebuilt on every refresh.
    signature_positions: HashMap<SignatureChannel, Vec2<Millimeters>>,
    /// Last emitted rotation per signature channel - see
    /// [`Self::signature_positions`].
    signature_rotations: HashMap<SignatureChannel, RotationRad>,
    /// Travel a signature channel must make from its last emitted
    /// position before the hash sees the move (`--signature-
    /// hysteresis-mm`, tunable in the parameters card).
    pub signature_hysteresis: Millimeters,
    /// Debounced dead-zone hit sets for the signature - a contact
    /// must hold its changed slot set `ZONE_HIT_STABILITY` refreshes
    /// before the indicators repaint (an intermittent ghost flapping
    /// in and out of its zone never stabilizes).
    signature_zone_hits: HashMap<DeadZoneName, ZoneHitState>,
}

/// Default for [`SharedState::signature_hysteresis`] - sensor noise
/// parked on a quantization boundary stays sub-threshold, real
/// motion propagates.
pub const DEFAULT_SIGNATURE_HYSTERESIS: Millimeters = Millimeters::new(1.0);

/// Rotation hysteresis per millimeter of position hysteresis (~2° at
/// the 1 mm default - roughly the same tangential error at typical
/// figure radii).
const ROTATION_PER_HYSTERESIS_MM: f64 = 0.035;

/// Frames a dead-zone hit set must hold its changed value before the
/// signature adopts it (~100 ms at a streaming 50 fps surface).
const ZONE_HIT_STABILITY: u8 = 5;

/// Field-overlay afterglow length in ms - a lifted field keeps a
/// decaying highlight for this long so short taps stay visible.
/// `draw` fades the fill over the same window.
pub(crate) const FIELD_GLOW_MS: u64 = 400;

/// Elapsed-time bucket for the afterglow signature input (ms) -
/// one repaint per step while the glow decays.
const GLOW_BUCKET_MS: u128 = 50;

/// Debounce state of one zone's hit set: the emitted set plus the
/// last seen set and how many refreshes it has already held - a
/// flapping A↔B contact keeps changing `last_seen`, so its streak
/// never reaches [`ZONE_HIT_STABILITY`] and the emitted set stays.
#[derive(Debug, Default, Clone)]
struct ZoneHitState {
    /// The set last hashed into the signature.
    emitted: Vec<TouchPointSlot>,
    /// The set computed on the previous refresh.
    last_seen: Vec<TouchPointSlot>,
    /// Consecutive refreshes `last_seen` was stable while differing
    /// from `emitted`.
    streak: u8,
}

/// Identity of a position/rotation channel in the hot signature -
/// the hysteresis maps key emitted values by who produced them, so a
/// contact jittering across a quantization boundary cannot flip the
/// hash every frame while a real move still propagates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SignatureChannel {
    /// Live touch point, keyed by its slot.
    Touch(TouchPointSlot),
    /// Tracked tangible, keyed by its tangible ID.
    Tracked(TangibleId),
    /// Raw pattern match, keyed by pattern plus its occurrence index
    /// within the frame - multi-instance and partial matches of one
    /// pattern would otherwise share an anchor and ping-pong the
    /// emitted value on every refresh.
    Match(PatternId, u32),
}

/// Sends a `ControlCommand` over the runtime's command channel - the
/// same path the interface servers take. Uses `try_lock`: the
/// status-sync timer calls `set_active` on the toggle buttons while
/// holding `state`, which re-fires `connect_toggled` on this same
/// thread - a blocking `lock()` would deadlock on the non-recursive
/// mutex. Dropping the (idempotent) command on contention is safe.
pub(crate) fn send_command(state: &Arc<Mutex<SharedState>>, command: ControlCommand) {
    if let Ok(s) = state.try_lock()
        && let Some(handle) = &s.command_handle
    {
        handle.try_send_command(command).ok();
    }
}

/// Like [`send_command`], but builds the command's payload under
/// the same try-lock - for commands that merge live state (e.g.
/// `SetCompletion` carrying the untouched fields). A blocking
/// `state.lock()` inside a `connect_toggled` handler deadlocks
/// whenever a sync tick holds the guard while calling `set_active`
/// (non-recursive mutex, same thread).
pub(crate) fn send_command_built(
    state: &Arc<Mutex<SharedState>>,
    build: impl FnOnce(&SharedState) -> ControlCommand,
) {
    if let Ok(s) = state.try_lock()
        && let Some(handle) = &s.command_handle
    {
        handle.try_send_command(build(&s)).ok();
    }
}

impl SharedState {
    /// Initial state from the launch options - `SetGuiVisible` and
    /// friends toggle the flags afterwards.
    pub fn new(options: &GuiOptions) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            touches: Vec::new(),
            unfiltered_touches: Vec::new(),
            matches: Vec::new(),
            tracked: Vec::new(),
            calibration: None,
            calibration_source: None,
            metrics: SessionMetrics::default(),
            stable_frames: 0,
            stable: false,
            training_match: None,
            mode: GuiMode::Live,
            device_error: None,
            device_info: None,
            message: None,
            visible: options.visible,
            rotation: options.rotation,
            canvas_size: Vec2::ZERO,
            card_footprints: Vec::new(),
            card_grabs: HashSet::new(),
            card_evaluated: HashSet::new(),
            background_alpha: options.background_alpha,
            background_alpha_request: None,
            dead_zones: Vec::new(),
            dead_zones_visible: options.dead_zones_visible,
            spells_visible: options.spells_visible,
            trajectories: Vec::new(),
            last_spell: None,
            spell_diagnostics: None,
            spell_training_progress: None,
            dead_zone_filtered: ContactCount::default(),
            field_suppressed: ContactCount::default(),
            field_passthrough: ContactCount::default(),
            gesture_slots: SlotSet::default(),
            consumed_slots: SlotSet::default(),
            field_set_count: FieldSetCount::default(),
            field_count: FieldCount::default(),
            occupied_fields: FieldCount::default(),
            edge_margin: Millimeters::new(0.0),
            edge_margin_visible: options.edge_margin_visible,
            fields_visible: options.fields_visible,
            field_sets: Vec::new(),
            field_set_rows: Vec::new(),
            field_cells: Vec::new(),
            field_set_wanted: HashSet::new(),
            field_set_hidden: HashSet::new(),
            spells: Vec::new(),
            spell_rows: Vec::new(),
            spell_markers: HashSet::new(),
            spell_candidates: Vec::new(),
            profiles: Vec::new(),
            ruler_visible: options.ruler_visible,
            grid_visible: options.grid_visible,
            positions_visible: options.positions_visible,
            seats_visible: options.seats_visible,
            seat_sessions: Vec::new(),
            touch_passthrough: options.touch_passthrough,
            input_region_diagnostics: InputRegionDiagnostics::default(),
            event_counts: BTreeMap::new(),
            last_event_position: None,
            filter_mode: options.filter_mode,
            completion: CompletionConfig::default(),
            legacy_mode: LegacyMode::default(),
            filter_stability: 0,
            profile_bounds_visible: false,
            render_mode: TangibleRenderMode::default(),
            vertices_visible: true,
            rotation_marker_visible: true,
            pattern_styles: Vec::new(),
            incoming_contacts: ContactCount::default(),
            edge_filtered: ContactCount::default(),
            mode_suppressed: ContactCount::default(),
            forwarded: ContactCount::default(),
            command_handle: None,
            hot_signature_cache: 0,
            signature_positions: HashMap::new(),
            signature_rotations: HashMap::new(),
            signature_hysteresis: options.signature_hysteresis,
            signature_zone_hits: HashMap::new(),
        }))
    }

    /// The single free contact when exactly one is active - the
    /// precondition of the touch-positioned `Add` buttons (dead
    /// zones, seats). "Free" means neither bound to a matched
    /// tangible nor inside a card's footprint: a marker resting on
    /// the table and the tap on the `Add` button itself must not
    /// break the count - live mode keeps card contacts in `touches`
    /// so `matches`' `touch_indices` stay aligned.
    pub(crate) fn single_touch(&self) -> Option<&TouchPoint> {
        let bound: HashSet<usize> = self
            .matches
            .iter()
            .flat_map(|pattern_match| pattern_match.all_indices())
            .collect();
        let mut free = self
            .touches
            .iter()
            .enumerate()
            .filter(|(index, touch)| !bound.contains(index) && !self.inside_card(touch.pos));
        match (free.next(), free.next()) {
            (Some((_, touch)), None) => Some(touch),
            _ => None,
        }
    }

    /// Next free `seat-N` name across every session's roster - the
    /// session name is fixed (`gui`), the seat names count up.
    pub(crate) fn next_seat_name(&self) -> String {
        (1..)
            .map(|index| format!("seat-{index}"))
            .find(|name| {
                !self
                    .seat_sessions
                    .iter()
                    .flat_map(|session| session.seats.iter())
                    .any(|seat| seat.name.as_str() == name)
            })
            .unwrap_or_else(|| "seat-gui".to_string())
    }

    /// Next free `zone-N` name for a GUI-created dead zone.
    pub(crate) fn next_zone_name(&self) -> String {
        (1..)
            .map(|index| format!("zone-{index}"))
            .find(|name| {
                !self
                    .dead_zones
                    .iter()
                    .any(|zone| zone.name.as_str() == name)
            })
            .unwrap_or_else(|| "zone-gui".to_string())
    }

    /// Next free `set-N` name for a GUI-created field set.
    pub(crate) fn next_set_name(&self) -> String {
        (1..)
            .map(|index| format!("set-{index}"))
            .find(|name| !self.field_sets.iter().any(|set| set.name.as_str() == name))
            .unwrap_or_else(|| "set-gui".to_string())
    }

    /// Whether the millimeter position lands inside a visible card's
    /// footprint - the per-contact half of `filter_card_touches`,
    /// shared with `single_touch`. `false` without calibration,
    /// canvas size or cards.
    /// Whether the position lands inside a visible card's
    /// footprint - such contacts are GUI interactions (also the
    /// Sankey pane's "cards" sink).
    pub(crate) fn inside_card(&self, pos: Vec2<Millimeters>) -> bool {
        let Some(cal) = self.calibration else {
            return false;
        };
        if self.card_footprints.is_empty() || self.canvas_size.x <= 0.0 {
            return false;
        }
        let px = cal.mm_to_screen(pos, self.canvas_size, self.rotation);
        self.card_footprints
            .iter()
            .filter(|card| card.visible)
            .any(|card| card.contains(px))
    }

    /// Quarter-millimeter buckets for the signature's position
    /// channels - sensor jitter below ~0.25 mm is sub-pixel at
    /// typical surface scales and must not force a repaint.
    fn pos_bucket(pos: Vec2<Millimeters>) -> (i64, i64) {
        ((pos.x * 4.0).round() as i64, (pos.y * 4.0).round() as i64)
    }

    /// Rotation bucket (~0.6°) - matches the 0.25 mm position grid
    /// at typical figure radii.
    fn rad_bucket(value: RotationRad) -> i64 {
        (value.as_f64() * 100.0).round() as i64
    }

    /// Emits `pos` for `channel` through the position hysteresis:
    /// the channel's last emitted value is re-emitted while the live
    /// value stays within `signature_hysteresis` of it - a contact
    /// parked on a quantization boundary cannot flip the hash every
    /// frame the way raw `pos_bucket` could.
    fn emit_position(
        &self,
        positions: &mut HashMap<SignatureChannel, Vec2<Millimeters>>,
        hasher: &mut DefaultHasher,
        channel: SignatureChannel,
        pos: Vec2<Millimeters>,
    ) {
        let hysteresis = self.signature_hysteresis.as_f64();
        let emitted = match self.signature_positions.get(&channel) {
            Some(&last) if last.distance_f64(&pos) < hysteresis => last,
            _ => pos,
        };
        positions.insert(channel, emitted);
        Self::pos_bucket(emitted).hash(hasher);
    }

    /// Same hysteresis as [`Self::emit_position`] for rotation
    /// channels, scaled by [`ROTATION_PER_HYSTERESIS_MM`].
    fn emit_rotation(
        &self,
        rotations: &mut HashMap<SignatureChannel, RotationRad>,
        hasher: &mut DefaultHasher,
        channel: SignatureChannel,
        rotation: RotationRad,
    ) {
        let hysteresis =
            RotationRad::new(self.signature_hysteresis.as_f64() * ROTATION_PER_HYSTERESIS_MM);
        let emitted = match self.signature_rotations.get(&channel) {
            Some(&last) if last.signed_delta_to(rotation).abs() < hysteresis => last,
            _ => rotation,
        };
        rotations.insert(channel, emitted);
        hasher.write_i64(Self::rad_bucket(emitted));
    }

    /// Cached [`Self::compute_hot_signature`] - refreshed once per
    /// frame by the writer via [`Self::refresh_hot_signature`].
    /// The ~10 Hz card ticks and the draw timer only read the
    /// cache, so hashing runs per published frame instead of per
    /// reader tick (and not at all while the table is idle).
    pub(crate) fn hot_signature(&self) -> u64 {
        self.hot_signature_cache
    }

    /// Recomputes and caches [`Self::hot_signature`] - call after
    /// the per-frame channels (`touches`, `unfiltered_touches`,
    /// `tracked`, `matches`, `trajectories`) were written.
    pub(crate) fn refresh_hot_signature(&mut self) {
        self.hot_signature_cache = self.compute_hot_signature();
    }

    /// Change-detection hash over the per-frame channels
    /// [`crate::draw`] paints and the live card widgets read.
    /// Position/rotation channels pass through per-identity
    /// hysteresis ([`Self::emit_position`]/[`Self::emit_rotation`])
    /// so resting-object jitter cannot flap a quantization boundary
    /// into per-frame repaints. Metrics are intentionally excluded -
    /// see [`Self::frames_moved`].
    fn compute_hot_signature(&mut self) -> u64 {
        let mut hasher = DefaultHasher::new();
        let mut positions = HashMap::new();
        let mut rotations = HashMap::new();
        for touch in &self.touches {
            touch.slot.hash(&mut hasher);
            self.emit_position(
                &mut positions,
                &mut hasher,
                SignatureChannel::Touch(touch.slot),
                touch.pos,
            );
        }
        for tangible in &self.tracked {
            tangible.id.hash(&mut hasher);
            tangible.pattern_id.hash(&mut hasher);
            tangible.pending.hash(&mut hasher);
            self.emit_position(
                &mut positions,
                &mut hasher,
                SignatureChannel::Tracked(tangible.id),
                tangible.center,
            );
            self.emit_rotation(
                &mut rotations,
                &mut hasher,
                SignatureChannel::Tracked(tangible.id),
                tangible.rotation_rad,
            );
        }
        let mut match_instances: HashMap<PatternId, u32> = HashMap::new();
        for pattern_match in &self.matches {
            pattern_match.pattern_id.hash(&mut hasher);
            pattern_match.pattern_name.hash(&mut hasher);
            pattern_match.partial.hash(&mut hasher);
            for index in pattern_match.all_indices() {
                hasher.write_usize(index);
            }
            let instance = match_instances.entry(pattern_match.pattern_id).or_insert(0);
            let channel = SignatureChannel::Match(pattern_match.pattern_id, *instance);
            *instance += 1;
            self.emit_position(&mut positions, &mut hasher, channel, pattern_match.center);
            self.emit_rotation(
                &mut rotations,
                &mut hasher,
                channel,
                pattern_match.rotation_rad,
            );
        }
        let mut zone_hits = HashMap::new();
        // Trajectory samples are append-only - already emitted points
        // never move and the newest point is ≥2 mm from its
        // predecessor by construction, so the sample count plus the
        // anchor point capture every visible change (a new stroke
        // adds a trajectory) without per-point position hashing.
        self.trajectories.len().hash(&mut hasher);
        for trajectory in &self.trajectories {
            trajectory.len().hash(&mut hasher);
            if let Some(anchor) = trajectory.first() {
                Self::pos_bucket(*anchor).hash(&mut hasher);
            }
        }
        // Suppressed contacts feed the dead-zone hit indicators
        // (card dots/slots and ring faces), not the canvas - hash
        // the per-zone hitting slot set instead of positions, so a
        // contact jittering inside its zone keeps the indicator
        // stable. Tracking IDs stay out deliberately (a ghost
        // re-identifies constantly) and the set is debounced per
        // zone: an intermittent contact flapping in and out never
        // holds a new set long enough to emit it.
        for zone in &self.dead_zones {
            if !zone.enabled {
                continue;
            }
            let mut hits: Vec<TouchPointSlot> = self
                .unfiltered_touches
                .iter()
                .filter(|touch| zone.contains(&touch.pos))
                .map(|touch| touch.slot)
                .collect();
            hits.sort_unstable();
            zone.name.hash(&mut hasher);
            let state = self
                .signature_zone_hits
                .get(&zone.name)
                .cloned()
                .unwrap_or_default();
            let (emitted, streak) = if hits == state.last_seen {
                if hits == state.emitted {
                    // Stable and already hashed - nothing pending.
                    (state.emitted, 0)
                } else if state.streak.saturating_add(1) >= ZONE_HIT_STABILITY {
                    (hits.clone(), 0)
                } else {
                    (state.emitted, state.streak.saturating_add(1))
                }
            } else {
                (state.emitted, 0)
            };
            zone_hits.insert(
                zone.name.clone(),
                ZoneHitState {
                    emitted: emitted.clone(),
                    last_seen: hits,
                    streak,
                },
            );
            emitted.hash(&mut hasher);
        }
        // Per-set field occupancy feeds the field-sets card's meter
        // and can resolve on an idle `Engine::tick` (the last
        // contact's lift confirming) where no device frame arrives -
        // hash name+counts so that resolution still repaints.
        for row in &self.field_set_rows {
            row.name.as_str().hash(&mut hasher);
            row.occupied_count.hash(&mut hasher);
            row.pending_count.hash(&mut hasher);
        }
        // Per-cell live state drives the field overlay's highlight,
        // counters and afterglow: pending/totals change with device
        // traffic; the `last_occupied` elapsed bucket keeps repaints
        // coming while the glow decays - saturated at FIELD_GLOW_MS
        // so an idle surface goes still again.
        for cell in &self.field_cells {
            cell.pending.as_u32().hash(&mut hasher);
            cell.forwarded_total.as_u32().hash(&mut hasher);
            cell.suppressed_total.as_u32().hash(&mut hasher);
            cell.last_occupied
                .map(|at| at.elapsed().as_millis().min(u128::from(FIELD_GLOW_MS)) / GLOW_BUCKET_MS)
                .hash(&mut hasher);
        }
        self.signature_zone_hits = zone_hits;
        self.signature_positions = positions;
        self.signature_rotations = rotations;
        hasher.finish()
    }

    /// Whether the metrics counters moved since `frames` - the
    /// canvas deliberately does *not* gate on metrics: every
    /// published frame bumps the counters, so folding them into
    /// the repaint signature would render continuously while a
    /// resting field streams. Metric-driven card widgets gate on
    /// this instead - a stable frame count means no frame
    /// arrived and every meter is static.
    pub(crate) fn frames_moved(&self, last: u64) -> bool {
        self.metrics.frames.as_u64() != last
    }

    /// Signature over the command/toggle-driven fields [`crate::draw`]
    /// paints - compared exactly via their `Debug` rendering. Too
    /// expensive for every tick; the draw timer checks it on a slower
    /// cadence since these overlays tolerate a fraction-of-a-second
    /// repaint lag.
    pub(crate) fn cold_signature(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        format!(
            "{:?}{:?}{:?}",
            (
                &self.device_error,
                &self.message,
                &self.calibration,
                &self.rotation,
                std::mem::discriminant(&self.mode),
                &self.stable,
                // The status text only ever shows the counter while
                // it ramps toward the threshold - capped here so the
                // unbounded per-frame increment of a resting contact
                // set cannot flip the cold signature into a fullscreen
                // repaint every check.
                &self.stable_frames.min(STABLE_THRESHOLD),
                &self.training_match,
                &self.profile_bounds_visible,
                &self.render_mode,
                &self.pattern_styles,
            ),
            (
                &self.spells_visible,
                &self.spell_diagnostics,
                &self.spell_candidates,
                &self.spells,
                &self.spell_markers,
                &self.last_spell.as_ref().map(|(matched, _)| matched),
                &self.field_set_wanted,
                &self.field_set_hidden,
                &self.vertices_visible,
                &self.rotation_marker_visible,
            ),
            (
                &self.edge_margin_visible,
                &self.edge_margin,
                &self.fields_visible,
                &self.field_sets,
                &self.grid_visible,
                &self.positions_visible,
                &self.ruler_visible,
                &self.seats_visible,
                &self.seat_sessions,
                &self.dead_zones_visible,
                &self.dead_zones,
            )
        )
        .hash(&mut hasher);
        hasher.finish()
    }

    /// Whether the spell-match flash is still fading - the only
    /// time-animated scene element, so it repaints without a
    /// signature change for its ~1.5 s fade.
    pub(crate) fn spell_flash_active(&self) -> bool {
        self.last_spell
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed().as_secs_f64() < 1.6)
    }

    pub(crate) fn is_card_contact(&self, touch: &TouchPoint) -> bool {
        self.card_grabs.contains(&touch.slot)
    }

    /// Refreshes `card_grabs` against the raw frame's touch set:
    /// slots seen for the first time get one `inside_card` probe at
    /// touch-down and stay grabbed for their whole lifetime; lifted
    /// slots drop out of both sets. Called on the *unfiltered* set -
    /// in non-live modes `filter_card_touches` drops card contacts
    /// afterwards, which is exactly what the grab feeds.
    pub fn sync_card_grabs(&mut self, touches: &[TouchPoint]) {
        let live: HashSet<TouchPointSlot> = touches.iter().map(|touch| touch.slot).collect();
        self.card_grabs.retain(|slot| live.contains(slot));
        self.card_evaluated.retain(|slot| live.contains(slot));
        let grabbed: Vec<TouchPointSlot> = touches
            .iter()
            .filter(|touch| {
                !self.card_evaluated.contains(&touch.slot) && self.inside_card(touch.pos)
            })
            .map(|touch| touch.slot)
            .collect();
        self.card_grabs.extend(grabbed);
        self.card_evaluated.extend(live);
    }

    /// Drops contacts that land inside a visible card's footprint -
    /// card taps are GUI interactions, not surface figure points:
    /// they must not disturb the training stability window or draw a
    /// surface dot. No-op without calibration, canvas size or cards.
    pub fn filter_card_touches(&self, touches: &mut Vec<TouchPoint>) {
        touches.retain(|touch| !self.is_card_contact(touch));
    }
}

/// Whether the shared state's mode runs the detection engine on
/// frames. `Live` and `SpellTraining` both do - spell training feeds
/// its episodes from `process_inner`; only `Training` (profile
/// capture) bypasses the engine for its stability window.
pub fn mode_runs_engine(state: &Arc<Mutex<SharedState>>) -> bool {
    state
        .lock()
        .map(|s| matches!(s.mode, GuiMode::Live | GuiMode::SpellTraining))
        .unwrap_or(true)
}
