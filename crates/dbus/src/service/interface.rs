//! `#[interface]` impl for [`EngineService`] - the D-Bus wire
//! surface. Method bodies delegate into the `crate::service::api`
//! topic modules; `#[zbus(signal)]` declarations stay inline (they
//! are part of the interface contract).
//!
//! zbus generates one `Interface` impl per `#[interface]` block, so
//! the methods of `org.tangibleobjects.Engine1` cannot be split
//! across impl blocks - delegation keeps the file readable instead.
//! The NewType arguments are wire-transparent: `zbus::Type`
//! maps them onto the same `s`/`u`/`t`/`d` signatures the plain
//! string/integer args produced before.

use smearor_commons_geometry::SmoothingAlpha;
use std::path::Path;
use tangible_objects_model::AffinityFactor;
use tangible_objects_model::DeadZoneName;
use tangible_objects_model::FieldSetName;
use tangible_objects_model::FrameCount;
use tangible_objects_model::HandName;
use tangible_objects_model::Owner;
use tangible_objects_model::PatternId;
use tangible_objects_model::PatternName;
use tangible_objects_model::PatternTolerance;
use tangible_objects_model::RecordLabel;
use tangible_objects_model::SeatId;
use tangible_objects_model::SeatName;
use tangible_objects_model::SeatSessionName;
use tangible_objects_model::SpellName;
use tangible_objects_model::StageName;
use tangible_objects_model::TangibleId;
use tangible_objects_model::TangibleSetId;
use tangible_objects_model::TangibleSetState;
use tangible_objects_model::TouchPoint;
use tangible_objects_model::TrackedTangible;
use tangible_objects_runtime::ProfileInfo;
use zbus::fdo;
use zbus::interface;
use zbus::message::Header;
use zbus::object_server::SignalEmitter;

use crate::service::api;
use crate::service::engine_service::EngineService;

#[interface(name = "org.tangibleobjects.Engine1")]
impl EngineService {
    /// All currently tracked tangibles.
    async fn list_tangibles(&self) -> Vec<TrackedTangible> {
        api::tangibles::list_tangibles(self).await
    }

    /// Active touch points of the last processed frame.
    async fn touch_points(&self) -> Vec<TouchPoint> {
        api::tangibles::touch_points(self).await
    }

    /// Tangible Object Sets joined with their live activation state.
    async fn sets(&self) -> Vec<TangibleSetState> {
        api::sets::sets(self).await
    }

    /// Center `(x, y)` and rotation (radians) of one tangible by
    /// tracking ID; fails when the ID is not tracked.
    async fn get_pose(&self, id: TangibleId) -> fdo::Result<(f64, f64, f64)> {
        api::tangibles::get_pose(self, id).await
    }

    /// Loaded figure profiles - `owner` filters to one owning
    /// application (`""` for all), `static_only` keeps only owner-less
    /// static profiles.
    async fn list_profiles(&self, owner: Owner, static_only: bool) -> Vec<ProfileInfo> {
        api::profiles::list_profiles(self, &owner, static_only).await
    }

    /// Attached input device as a flat key-value list
    /// (`name`, `x_res`, `y_res`, `x_min`, `x_max`, `y_min`, `y_max`);
    /// empty values when no device/calibration is known.
    async fn device_info(&self) -> Vec<(String, String)> {
        api::device::device_info(self).await
    }

    /// Live recording status as a flat key-value list; empty while no
    /// session is or was active.
    async fn recording_status(&self) -> Vec<(String, String)> {
        api::recording::recording_status(self).await
    }

    /// Switches the filter proxy's suppression policy
    /// (`off`/`immediate`/`gated`/`guarded`); `stability > 0` overrides
    /// the consecutive-matched-frames gate, `0` keeps it. `stage`
    /// narrows the switch to that scope's tangible stage, `""` applies
    /// to all.
    async fn set_filter_mode(
        &self,
        mode: &str,
        stability: FrameCount,
        stage: StageName,
    ) -> fdo::Result<()> {
        api::filter::set_filter_mode(self, mode, stability, stage).await
    }

    /// Claims or creates a pipeline stage for `name` (EVENT_PIPELINE.md
    /// phase 7) - persists until `UnregisterStage`.
    async fn register_stage(&self, name: StageName) -> fdo::Result<()> {
        api::stage::register_stage(self, name).await
    }

    /// Removes the pipeline stage for `name` - its suppression state
    /// dies with it.
    async fn unregister_stage(&self, name: StageName) -> fdo::Result<()> {
        api::stage::unregister_stage(self, name).await
    }

    /// Starts a training session capturing a new profile with `name`.
    async fn train_profile(&self, name: PatternName) -> fdo::Result<()> {
        api::training::train_profile(self, name).await
    }

    /// Starts a spell training session (SPELLS.md's
    /// learn-by-repetition): the next completed gesture episodes
    /// become the trained spell's template and corridor; the finished
    /// spell registers persistently. `arming_toml` is the `[arming]`
    /// table's TOML (e.g. `type = "five-finger-tap"`); an empty
    /// string means `free`.
    async fn train_spell(&self, name: SpellName, arming_toml: &str) -> fdo::Result<()> {
        api::training::train_spell(self, name, arming_toml).await
    }

    /// Starts a recording session writing `<base_path>.jsonl` +
    /// `<base_path>.evtest`; an empty `label` records unlabeled.
    async fn start_recording(&self, base_path: &str, label: RecordLabel) -> fdo::Result<()> {
        api::recording::start_recording(self, std::path::Path::new(base_path), label).await
    }

    /// Stops the active recording session.
    async fn stop_recording(&self) -> fdo::Result<()> {
        api::recording::stop_recording(self).await
    }

    /// Sets the ground-truth label for subsequent recorded frames; an empty
    /// string clears it.
    async fn set_record_label(&self, label: RecordLabel) -> fdo::Result<()> {
        api::recording::set_record_label(self, label).await
    }

    /// A new tangible was detected and is now tracked.
    #[zbus(signal)]
    pub async fn tangible_added(
        emitter: &SignalEmitter<'_>,
        tangible: &TrackedTangible,
    ) -> zbus::Result<()>;

    /// A tracked tangible's pose changed.
    #[zbus(signal)]
    pub async fn tangible_moved(
        emitter: &SignalEmitter<'_>,
        tangible: &TrackedTangible,
    ) -> zbus::Result<()>;

    /// A tracked tangible expired.
    #[zbus(signal)]
    pub async fn tangible_removed(
        emitter: &SignalEmitter<'_>,
        tangible: &TrackedTangible,
    ) -> zbus::Result<()>;

    /// The set of active touch points changed.
    #[zbus(signal)]
    pub async fn touch_points_updated(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    /// All mandatory set members became present (TOS-ADD).
    #[zbus(signal)]
    pub async fn set_added(emitter: &SignalEmitter<'_>, set_id: TangibleSetId) -> zbus::Result<()>;

    /// The last mandatory set member disappeared (TOS-REM).
    #[zbus(signal)]
    pub async fn set_removed(
        emitter: &SignalEmitter<'_>,
        set_id: TangibleSetId,
    ) -> zbus::Result<()>;

    /// A member tangible appeared in an active set (TOS-OBJ-ADD).
    #[zbus(signal)]
    pub async fn object_added(
        emitter: &SignalEmitter<'_>,
        set_id: TangibleSetId,
        tangible: &TrackedTangible,
    ) -> zbus::Result<()>;

    /// A member tangible disappeared (TOS-OBJ-REM).
    #[zbus(signal)]
    pub async fn object_removed(
        emitter: &SignalEmitter<'_>,
        set_id: TangibleSetId,
        tangible: &TrackedTangible,
    ) -> zbus::Result<()>;

    /// Active missing-pin completion configuration as a flat tuple
    /// (`radius_factor`, `max_missing`, `persist`, `mode`,
    /// `affinity_factor`, `smoothing_alpha`) - empty strings are
    /// impossible here; when nothing was published yet all values are
    /// defaults.
    async fn completion(&self) -> (f64, u32, bool, String, f64, f64) {
        api::completion::completion(self).await
    }

    /// Replaces the missing-pin completion configuration (`mode` is
    /// `match` or `exact`; `max_missing` must be 1 or 2; `affinity`
    /// widens incumbent tolerances, `smoothing` is the position EMA
    /// alpha).
    async fn set_completion(
        &self,
        radius_factor: f64,
        max_missing: u32,
        persist: bool,
        mode: &str,
        affinity: AffinityFactor,
        smoothing: SmoothingAlpha,
    ) -> fdo::Result<()> {
        api::completion::set_completion(
            self,
            radius_factor,
            max_missing,
            persist,
            mode,
            affinity,
            smoothing,
        )
        .await
    }

    /// Runs the deviation analysis over a recording artifact on the
    /// daemon host - same `mode`/`profiles_dir` semantics as the MCP
    /// `analyze_recording` tool (`"contacts"` re-evaluates every
    /// same-size contact subset of each frame).
    async fn analyze_recording(
        &self,
        path: &str,
        mode: &str,
        profiles_dir: &str,
    ) -> fdo::Result<String> {
        api::analysis::analyze_recording(self, path, mode, profiles_dir).await
    }

    /// Pairwise profile-collision analysis over a profile directory -
    /// every pair's minimum achievable max deviation over same-size
    /// contact subsets, classified as Safe/Partial/Exact risk.
    async fn analyze_similarity(&self, profiles_dir: &str) -> fdo::Result<String> {
        api::analysis::analyze_similarity(self, profiles_dir).await
    }

    /// Session metrics as JSON (uptime, re-ID churn, match quality,
    /// per-slot contact stability).
    async fn metrics(&self) -> String {
        api::metrics::metrics(self).await
    }

    /// Resets the session metric counters.
    async fn reset_metrics(&self) -> fdo::Result<()> {
        api::metrics::reset_metrics(self).await
    }

    /// The user-facing message currently displayed in the GUI overlay;
    /// `""` when none is set.
    async fn message(&self) -> String {
        api::message::message(self).await
    }

    /// Shows a user-facing message in the GUI overlay; an empty string
    /// clears it.
    async fn show_message(&self, text: &str) -> fdo::Result<()> {
        api::message::show_message(self, text).await
    }

    /// Reads a recording artifact file (`*.jsonl`, `*.evtest`,
    /// `*.dataset.jsonl`, no `..` components) from the daemon host.
    async fn recording_artifact(&self, path: &str) -> fdo::Result<String> {
        api::recording::recording_artifact(self, Path::new(path)).await
    }

    /// Shows or hides the daemon-embedded GUI window (`--gui` mode) -
    /// ignored on headless daemons.
    async fn set_gui_visible(&self, visible: bool) -> fdo::Result<()> {
        api::gui::set_gui_visible(self, visible).await
    }

    /// Quarter-turn the GUI canvas renders: `"0"`, `"90"`, `"180"` or
    /// `"270"` degrees clockwise from the viewer's perspective -
    /// stored as display state on headless daemons.
    async fn set_display_rotation(&self, rotation: &str) -> fdo::Result<()> {
        api::gui::set_display_rotation(self, rotation).await
    }

    /// The display rotation as last set (`--display-rotation` or
    /// `set_display_rotation`): `"0"`, `"90"`, `"180"` or `"270"`.
    /// Field-set registrants need it to convert display coordinates
    /// to panel-native millimeters.
    async fn display_rotation(&self) -> String {
        api::gui::display_rotation(self).await
    }

    /// Shows or hides the dead-zone overlay on the GUI canvas -
    /// ignored on headless daemons.
    async fn set_dead_zones_visible(&self, visible: bool) -> fdo::Result<()> {
        api::gui::set_dead_zones_visible(self, visible).await
    }

    /// Sets the GUI canvas background opacity in percent, 0-100 -
    /// ignored on headless daemons.
    async fn set_background_alpha(&self, percent: u8) -> fdo::Result<()> {
        api::gui::set_background_alpha(self, percent).await
    }

    /// Shows or hides the edge-margin overlay on the GUI canvas -
    /// ignored on headless daemons.
    async fn set_edge_margin_visible(&self, visible: bool) -> fdo::Result<()> {
        api::gui::set_edge_margin_visible(self, visible).await
    }

    /// Shows or hides the field-set overlay on the GUI canvas -
    /// ignored on headless daemons.
    async fn set_fields_visible(&self, visible: bool) -> fdo::Result<()> {
        api::gui::set_fields_visible(self, visible).await
    }

    /// Shows or hides the ruler overlay on the GUI canvas - ignored
    /// on headless daemons.
    async fn set_ruler_visible(&self, visible: bool) -> fdo::Result<()> {
        api::gui::set_ruler_visible(self, visible).await
    }

    /// Shows or hides the grid overlay on the GUI canvas - ignored
    /// on headless daemons.
    async fn set_grid_visible(&self, visible: bool) -> fdo::Result<()> {
        api::gui::set_grid_visible(self, visible).await
    }

    /// Shows or hides the positions overlay on the GUI canvas -
    /// ignored on headless daemons.
    async fn set_positions_visible(&self, visible: bool) -> fdo::Result<()> {
        api::gui::set_positions_visible(self, visible).await
    }

    /// Lets touches pass through the GTK window to the desktop
    /// beneath, except where GUI elements are hit - ignored on
    /// headless daemons, Wayland only.
    async fn set_touch_passthrough(&self, enabled: bool) -> fdo::Result<()> {
        api::gui::set_touch_passthrough(self, enabled).await
    }

    /// Registers a figure profile at runtime: `points` is the flat pin
    /// list `[x0, y0, x1, y1, ...]` in mm. `spawn_on_partial` allows
    /// partial spawns (SPAWN_AS_PARTIAL.md); `spawn_stability = 0` keeps
    /// the profile default. Queued to the device loop; fingerprint
    /// collisions are rejected there - verify via `list_profiles`.
    #[allow(clippy::too_many_arguments)]
    async fn register_pattern(
        &self,
        name: PatternName,
        points: Vec<f64>,
        tolerance: PatternTolerance,
        owner: Owner,
        persistent: bool,
        spawn_on_partial: bool,
        spawn_stability: FrameCount,
        stage: StageName,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        api::pattern::register_pattern(
            self,
            name,
            points,
            tolerance,
            owner,
            persistent,
            spawn_on_partial,
            spawn_stability,
            stage,
            &header,
        )
        .await
    }

    /// Compares a candidate profile (`points` flat `[x0, y0, ...]` mm)
    /// against the registered patterns - `(found, pattern_id, identical,
    /// owner)`: `found` means `register_pattern` would collide,
    /// `identical` flags exact fingerprint equality, `owner` names the
    /// claiming application (`""` = owner-less, claimable).
    async fn find_profile(
        &self,
        name: PatternName,
        points: Vec<f64>,
        tolerance: PatternTolerance,
    ) -> fdo::Result<(bool, u32, bool, String)> {
        api::pattern::find_profile(self, name, points, tolerance).await
    }

    /// Claims an owner-less profile for `owner` - an empty `owner`
    /// defaults to the caller's unique bus name like
    /// `register_pattern`. The profile is addressed by ID -
    /// `find_profile`'s result carries it; profile names are not
    /// unique. `enable` activates the profile in the same operation.
    /// Returns the claimed pattern ID.
    async fn claim_profile(
        &self,
        id: PatternId,
        owner: Owner,
        enable: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<u32> {
        api::pattern::claim_profile(self, id, owner, enable, &header).await
    }

    /// Releases `owner`'s claim on a profile - an empty `owner`
    /// defaults to the caller's unique bus name. `disable`
    /// deactivates the profile in the same operation. Returns the
    /// released pattern ID; the profile stays registered and keeps
    /// matching.
    async fn release_profile(
        &self,
        id: PatternId,
        owner: Owner,
        disable: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<u32> {
        api::pattern::release_profile(self, id, owner, disable, &header).await
    }

    /// Claimed seat sessions with their rosters - the JSON-serialized
    /// `SeatSession` array (TANGIBLE_OBJECTS_TABLE_TOP_SEAT.md).
    async fn seat_sessions(&self) -> fdo::Result<String> {
        api::seats::seat_sessions(self).await
    }

    /// Claims or creates a seat session - an empty `owner` defaults to
    /// the caller's unique bus name (disconnect cleanup comes with
    /// it). Re-claiming is idempotent for the same owner.
    async fn claim_seat_session(
        &self,
        name: SeatSessionName,
        owner: Owner,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        api::seats::claim_seat_session(self, name, owner, &header).await
    }

    /// Releases `owner`'s claim on a seat session - its seats are
    /// removed with it. An empty `owner` defaults to the caller's
    /// unique bus name.
    async fn release_seat_session(
        &self,
        name: SeatSessionName,
        owner: Owner,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        api::seats::release_seat_session(self, name, owner, &header).await
    }

    /// Adds a seat to a claimed session and returns its seat ID -
    /// marker-backed (`has_marker` + `marker` pattern) or virtual
    /// (`has_marker` false, `has_pose` pose applied). `anchor` indexes
    /// `TableSide::ALL` order (0 bottom, 1 left, 2 top, 3 right) for
    /// edge seats and `TableCorner::ALL` order offset by 4 (4
    /// bottom-right, 5 bottom-left, 6 top-left, 7 top-right) for
    /// corner seats, a NaN `offset` means the edge center,
    /// `orientation` is radians. An empty `owner` defaults to the
    /// caller's unique bus name.
    #[allow(clippy::too_many_arguments)]
    async fn add_seat(
        &self,
        session: SeatSessionName,
        owner: Owner,
        name: SeatName,
        has_marker: bool,
        marker: PatternId,
        has_pose: bool,
        anchor: u32,
        offset: f64,
        orientation: f64,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<u32> {
        api::seats::add_seat(
            self,
            session,
            owner,
            name,
            has_marker,
            marker,
            has_pose,
            anchor,
            offset,
            orientation,
            &header,
        )
        .await
    }

    /// Mutates a seat and returns its ID - an empty `name` keeps the
    /// current one, `marker_action` is 0 keep / 1 rebind to `marker` /
    /// 2 clear (virtual seat), `has_pose` applies a new pose
    /// (`anchor`/`offset`/`orientation` encoded like `add_seat`). An
    /// empty `owner` defaults to the caller's unique bus name.
    #[allow(clippy::too_many_arguments)]
    async fn update_seat(
        &self,
        seat: SeatId,
        owner: Owner,
        name: SeatName,
        marker_action: u32,
        marker: PatternId,
        has_pose: bool,
        anchor: u32,
        offset: f64,
        orientation: f64,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<u32> {
        api::seats::update_seat(
            self,
            seat,
            owner,
            name,
            marker_action,
            marker,
            has_pose,
            anchor,
            offset,
            orientation,
            &header,
        )
        .await
    }

    /// Removes a seat from its session - `owner` must own the seat's
    /// session; an empty `owner` defaults to the caller's unique bus
    /// name.
    async fn remove_seat(
        &self,
        seat: SeatId,
        owner: Owner,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<u32> {
        api::seats::remove_seat(self, seat, owner, &header).await
    }

    /// Shows or hides the seat overlay on the GUI canvas - ignored on
    /// headless daemons.
    async fn set_seats_visible(&self, visible: bool) -> fdo::Result<()> {
        api::seats::set_seats_visible(self, visible).await
    }

    /// Replaces a registered pattern's geometry while keeping its ID.
    #[allow(clippy::too_many_arguments)]
    async fn update_profile(
        &self,
        id: PatternId,
        name: PatternName,
        points: Vec<f64>,
        tolerance: PatternTolerance,
        spawn_on_partial: bool,
        spawn_stability: FrameCount,
        stage: StageName,
    ) -> fdo::Result<()> {
        api::pattern::update_profile(
            self,
            id,
            name,
            points,
            tolerance,
            spawn_on_partial,
            spawn_stability,
            stage,
        )
        .await
    }

    /// Removes a dynamically registered pattern by ID.
    async fn unregister_pattern(&self, id: PatternId) -> fdo::Result<()> {
        api::pattern::unregister_pattern(self, id).await
    }

    /// Registers an occupancy field set from a TOML string (same shape as
    /// `--fields` files).
    async fn register_field_set(
        &self,
        toml_str: &str,
        owner: Owner,
        persistent: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        api::field_set::register_field_set(self, toml_str, owner, persistent, &header).await
    }

    /// Removes a field set by name.
    async fn unregister_field_set(&self, name: FieldSetName) -> fdo::Result<()> {
        api::field_set::unregister_field_set(self, name).await
    }

    /// Registers a spell gesture from a TOML string (same shape as
    /// `spells.d` files: `name`, `fingers`, `corridor`, `[[strokes]]`
    /// plus the `[arming]` section, SPELLS.md).
    async fn register_spell(
        &self,
        toml_str: &str,
        owner: Owner,
        persistent: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        api::spell::register_spell(self, toml_str, owner, persistent, &header).await
    }

    /// Removes a registered spell by name.
    async fn unregister_spell(&self, name: SpellName) -> fdo::Result<()> {
        api::spell::unregister_spell(self, name).await
    }

    /// Registers a handprint from a TOML string (same shape as
    /// `hands.d` files: `name`, `tolerance`, `points` -
    /// SPELLS.md's per-user spells, bound via `five-finger-tap`
    /// arming).
    async fn register_hand_profile(
        &self,
        toml_str: &str,
        owner: Owner,
        persistent: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        api::hand::register_hand_profile(self, toml_str, owner, persistent, &header).await
    }

    /// Removes a registered handprint by name.
    async fn unregister_hand_profile(&self, name: HandName) -> fdo::Result<()> {
        api::hand::unregister_hand_profile(self, name).await
    }

    /// Blacklists a circular spot on the surface (`x`/`y` mm): contacts
    /// inside `radius` mm are dropped at ingest - ghost contacts never
    /// reach tracking or matching. `radius <= 0` picks the 10 mm
    /// default; `persistent` stores the zone in the runtime store.
    #[allow(clippy::too_many_arguments)]
    async fn register_dead_zone(
        &self,
        name: DeadZoneName,
        x: f64,
        y: f64,
        radius: f64,
        owner: Owner,
        persistent: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        api::dead_zone::register_dead_zone(self, name, x, y, radius, owner, persistent, &header)
            .await
    }

    /// Removes a dead zone by name.
    async fn unregister_dead_zone(&self, name: DeadZoneName) -> fdo::Result<()> {
        api::dead_zone::unregister_dead_zone(self, name).await
    }

    /// Removes every pattern and field set owned by `owner` - app
    /// cleanup hook; automatic cleanup also fires when a D-Bus caller's
    /// unique name vanishes.
    async fn unregister_owner(&self, owner: Owner) -> fdo::Result<()> {
        api::owner::unregister_owner(self, owner).await
    }

    /// A member tangible's pose changed in an active set (TOS-OBJ-MOV).
    #[zbus(signal)]
    pub async fn object_moved(
        emitter: &SignalEmitter<'_>,
        set_id: TangibleSetId,
        tangible: &TrackedTangible,
    ) -> zbus::Result<()>;

    /// A field became occupied (debounced placed transition).
    #[zbus(signal)]
    pub async fn field_placed(
        emitter: &SignalEmitter<'_>,
        set: &str,
        field: &str,
    ) -> zbus::Result<()>;

    /// A field became empty (debounced lifted transition).
    #[zbus(signal)]
    pub async fn field_lifted(
        emitter: &SignalEmitter<'_>,
        set: &str,
        field: &str,
    ) -> zbus::Result<()>;

    /// A field's debounced contact count changed.
    #[zbus(signal)]
    pub async fn field_count_changed(
        emitter: &SignalEmitter<'_>,
        set: &str,
        field: &str,
        count: u32,
    ) -> zbus::Result<()>;

    /// A lifecycle event occurred (profile/stage/field-set
    /// registration, completion/filter-mode changes, recording
    /// start/stop) - payload is the JSON-serialized `LifecycleEvent`
    /// (same event class the GraphQL `eventStream` exposes).
    #[zbus(signal)]
    pub async fn lifecycle_event(emitter: &SignalEmitter<'_>, event: &str) -> zbus::Result<()>;

    /// A seat event occurred (seat added/moved/removed, marker
    /// bound/absent) - payload is the JSON-serialized `SeatEvent`
    /// (same event class the GraphQL `eventStream` exposes).
    #[zbus(signal)]
    pub async fn seat_event(emitter: &SignalEmitter<'_>, event: &str) -> zbus::Result<()>;
}
