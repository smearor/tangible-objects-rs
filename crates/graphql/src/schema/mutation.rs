use std::path::PathBuf;

use async_graphql::Context;
use async_graphql::Error;
use async_graphql::Object;
use async_graphql::Result;
use tangible_objects_model::AddSeatResult;
use tangible_objects_model::ClaimProfileResult;
use tangible_objects_model::ClaimSeatSessionResult;
use tangible_objects_model::CompletionConfig;
use tangible_objects_model::DeadZone;
use tangible_objects_model::DeadZoneName;
use tangible_objects_model::DeadZoneRegistered;
use tangible_objects_model::DisplayRotation;
use tangible_objects_model::FieldSet;
use tangible_objects_model::FieldSetName;
use tangible_objects_model::FieldSetRegistered;
use tangible_objects_model::FilterMode;
use tangible_objects_model::FrameCount;
use tangible_objects_model::HandName;
use tangible_objects_model::HandProfile;
use tangible_objects_model::HandProfileRegistered;
use tangible_objects_model::Lifetime;
use tangible_objects_model::Owner;
use tangible_objects_model::PatternId;
use tangible_objects_model::PatternName;
use tangible_objects_model::PatternRegistered;
use tangible_objects_model::ProfileFile;
use tangible_objects_model::RecordLabel;
use tangible_objects_model::RegisterDeadZoneResult;
use tangible_objects_model::RegisterFieldSetResult;
use tangible_objects_model::RegisterHandProfileResult;
use tangible_objects_model::RegisterPatternResult;
use tangible_objects_model::RegisterSpellResult;
use tangible_objects_model::Registration;
use tangible_objects_model::RegistrationApplied;
use tangible_objects_model::ReleaseProfileResult;
use tangible_objects_model::ReleaseSeatSessionResult;
use tangible_objects_model::RemoveSeatResult;
use tangible_objects_model::SeatAdded;
use tangible_objects_model::SeatId;
use tangible_objects_model::SeatRemoved;
use tangible_objects_model::SeatSessionClaimed;
use tangible_objects_model::SeatSessionName;
use tangible_objects_model::SeatSessionReleased;
use tangible_objects_model::SeatUpdated;
use tangible_objects_model::Spell;
use tangible_objects_model::SpellArming;
use tangible_objects_model::SpellName;
use tangible_objects_model::SpellRegistered;
use tangible_objects_model::StageName;
use tangible_objects_model::UpdateSeatResult;
use tangible_objects_runtime::ControlCommand;
use tangible_objects_runtime::EngineHandle;

use crate::schema::input::AddSeatInput;
use crate::schema::input::RegisterDeadZoneInput;
use crate::schema::input::RegisterFieldSetInput;
use crate::schema::input::RegisterHandProfileInput;
use crate::schema::input::RegisterPatternInput;
use crate::schema::input::RegisterSpellInput;
use crate::schema::input::SpellArmingInput;
use crate::schema::input::UpdateSeatInput;

/// Control operations forwarded to the daemon's device loop.
pub struct MutationRoot;

#[Object]
impl MutationRoot {
    /// Switches the filter proxy's suppression policy
    /// (`off`/`immediate`/`gated`/`guarded`/`tangiblesOnly`); `stability`
    /// overrides the consecutive-matched-frames gate, `null` keeps it.
    /// `stage` narrows the switch to that scope's tangible stage,
    /// `null` broadcasts to all.
    async fn set_filter_mode(
        &self,
        ctx: &Context<'_>,
        mode: FilterMode,
        stability: Option<FrameCount>,
        stage: Option<StageName>,
    ) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetFilterMode {
                mode,
                stability,
                stage,
            })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Claims or creates a pipeline stage for `name` (EVENT_PIPELINE.md
    /// phase 7) - persists until `unregisterStage`, so a client can
    /// pre-configure the stage's policy before any `stage = "name"`
    /// pattern registers.
    async fn register_stage(&self, ctx: &Context<'_>, name: StageName) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::RegisterStage { name })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Removes the pipeline stage for `name` - its suppression state
    /// dies with it; patterns of that scope keep matching.
    async fn unregister_stage(&self, ctx: &Context<'_>, name: StageName) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::UnregisterStage { name })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Starts a training session that captures a new profile with the given
    /// name.
    async fn train_profile(&self, ctx: &Context<'_>, name: PatternName) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::TrainProfile(name))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Starts a spell training session (SPELLS.md's
    /// learn-by-repetition): the next `repetitions` completed
    /// gesture episodes (default 3) become the trained spell's
    /// template strokes and corridor; the finished spell registers
    /// persistently. `arming` selects the finished spell's trigger -
    /// `null` = `free`.
    async fn train_spell(
        &self,
        ctx: &Context<'_>,
        name: SpellName,
        arming: Option<SpellArmingInput>,
        repetitions: Option<i32>,
    ) -> Result<bool> {
        let arming = arming
            .as_ref()
            .map(SpellArming::try_from)
            .transpose()?
            .unwrap_or(SpellArming::Free);
        let repetitions = repetitions
            .map(usize::try_from)
            .transpose()
            .map_err(|_| Error::new("repetitions must be non-negative"))?;
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::TrainSpell {
                name,
                arming,
                repetitions,
            })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Starts a recording session writing `<base_path>.jsonl` +
    /// `<base_path>.evtest`, optionally labeled.
    async fn start_recording(
        &self,
        ctx: &Context<'_>,
        base_path: String,
        label: Option<RecordLabel>,
    ) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::StartRecording {
                base_path: PathBuf::from(base_path),
                label,
            })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Stops the active recording session.
    async fn stop_recording(&self, ctx: &Context<'_>) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::StopRecording)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Changes the ground-truth label applied to subsequent recorded frames;
    /// `null` clears it.
    async fn set_record_label(
        &self,
        ctx: &Context<'_>,
        label: Option<RecordLabel>,
    ) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetRecordLabel(label))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Replaces the missing-pin completion configuration. Takes a full
    /// config object - read the current one via the `completion` query,
    /// modify, write back (mutation applies from the next frame on).
    async fn set_completion(&self, ctx: &Context<'_>, config: CompletionConfig) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetCompletion(config))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Resets the session metric counters - call between automated
    /// test runs to isolate each series.
    async fn reset_metrics(&self, ctx: &Context<'_>) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::ResetMetrics)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Shows a user-facing message in the GUI (test-series steering);
    /// an empty string clears it.
    async fn show_message(&self, ctx: &Context<'_>, text: String) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::ShowMessage(text))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Shows or hides the daemon-embedded GUI window (`crates/gtk`,
    /// `--gui` mode) - the command is ignored on headless daemons.
    async fn set_gui_visible(&self, ctx: &Context<'_>, visible: bool) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetGuiVisible(visible))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Shows or hides the dead-zone overlay on the GUI canvas -
    /// ignored on headless daemons.
    async fn set_dead_zones_visible(&self, ctx: &Context<'_>, visible: bool) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetDeadZonesVisible(visible))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Sets the GUI canvas background opacity in percent, 0-100 -
    /// ignored on headless daemons.
    async fn set_background_alpha(&self, ctx: &Context<'_>, percent: u8) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetBackgroundAlpha(percent.into()))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Shows or hides the edge-margin overlay on the GUI canvas -
    /// ignored on headless daemons.
    async fn set_edge_margin_visible(&self, ctx: &Context<'_>, visible: bool) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetEdgeMarginVisible(visible))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Shows or hides the field-set overlay on the GUI canvas -
    /// ignored on headless daemons.
    async fn set_fields_visible(&self, ctx: &Context<'_>, visible: bool) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetFieldsVisible(visible))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Shows or hides the ruler overlay on the GUI canvas - ignored
    /// on headless daemons.
    async fn set_ruler_visible(&self, ctx: &Context<'_>, visible: bool) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetRulerVisible(visible))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Shows or hides the grid overlay on the GUI canvas - ignored
    /// on headless daemons.
    async fn set_grid_visible(&self, ctx: &Context<'_>, visible: bool) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetGridVisible(visible))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Shows or hides the positions overlay on the GUI canvas -
    /// ignored on headless daemons.
    async fn set_positions_visible(&self, ctx: &Context<'_>, visible: bool) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetPositionsVisible(visible))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Lets touches pass through the GTK window to the desktop
    /// beneath, except where GUI elements are hit - ignored on
    /// headless daemons, Wayland only.
    async fn set_touch_passthrough(&self, ctx: &Context<'_>, enabled: bool) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetTouchPassthrough(enabled))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Quarter-turn the GUI canvas renders (0/90/180/270 degrees) -
    /// needed when the desktop shows the touchscreen rotated. Ignored
    /// on headless daemons.
    async fn set_display_rotation(
        &self,
        ctx: &Context<'_>,
        rotation: DisplayRotation,
    ) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetDisplayRotation(rotation))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Registers a figure profile at runtime (DYNAMIC_PROFILES.md). The
    /// result union carries the assigned pattern ID or the typed
    /// rejection (`FINGERPRINT_COLLISION`, `PATTERN_NOT_FOUND`).
    async fn register_pattern(
        &self,
        ctx: &Context<'_>,
        input: RegisterPatternInput,
        owner: Option<Owner>,
        lifetime: Option<Lifetime>,
    ) -> Result<RegisterPatternResult> {
        let profile = ProfileFile::try_from(&input)?;
        let (command, rx) = ControlCommand::register(
            Registration::Pattern(profile),
            owner,
            lifetime.unwrap_or_default(),
        );
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(RegistrationApplied::Profile(pattern_id))) => {
                Ok(RegisterPatternResult::Registered(PatternRegistered {
                    pattern_id,
                }))
            }
            Ok(Ok(_)) => Err(Error::new(
                "device loop returned a mismatched registration result",
            )),
            Ok(Err(error)) => Ok(RegisterPatternResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the registration reply")),
        }
    }

    /// Replaces a registered pattern's geometry/name while keeping its
    /// ID. Applies to new matches only.
    async fn update_profile(
        &self,
        ctx: &Context<'_>,
        id: PatternId,
        input: RegisterPatternInput,
    ) -> Result<bool> {
        let profile = ProfileFile::try_from(&input)?;
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::UpdateProfile {
                id,
                profile: Box::new(profile),
            })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Claims an owner-less profile for `owner` - the application
    /// adopts a statically loaded or released profile so
    /// `unregisterOwner`/disconnect cleanup releases it back to owner-less instead of unregistering it. The profile is
    /// addressed by ID - `profileLookup`'s match carries it - since
    /// profile names are not unique. `enable` activates the profile
    /// in the same operation (cleanup reverts that activation).
    /// Re-claiming by the same owner is idempotent; a profile owned
    /// by someone else is rejected (`PROFILE_ALREADY_OWNED`).
    async fn claim_profile(
        &self,
        ctx: &Context<'_>,
        id: PatternId,
        owner: Owner,
        enable: Option<bool>,
    ) -> Result<ClaimProfileResult> {
        let (command, rx) = ControlCommand::claim_profile(id, owner, enable.unwrap_or(false));
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(claimed)) => Ok(ClaimProfileResult::Claimed(claimed)),
            Ok(Err(error)) => Ok(ClaimProfileResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the claim reply")),
        }
    }

    /// Releases `owner`'s claim on a profile - the profile stays
    /// registered and keeps matching; it only leaves the owner's
    /// cleanup scope. `disable` deactivates the profile in the same
    /// operation - the counterpart of `claimProfile`'s `enable`.
    /// Rejected when `owner` does not hold the claim
    /// (`PROFILE_NOT_OWNED_BY`).
    async fn release_profile(
        &self,
        ctx: &Context<'_>,
        id: PatternId,
        owner: Owner,
        disable: Option<bool>,
    ) -> Result<ReleaseProfileResult> {
        let (command, rx) = ControlCommand::release_profile(id, owner, disable.unwrap_or(false));
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(released)) => Ok(ReleaseProfileResult::Released(released)),
            Ok(Err(error)) => Ok(ReleaseProfileResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the release reply")),
        }
    }

    /// Claims or creates a seat session for `owner`
    /// (TANGIBLE_OBJECTS_TABLE_TOP_SEAT.md) - the seat-domain
    /// counterpart of `claimProfile`: re-claiming is idempotent for
    /// the same owner, a foreign claim is rejected
    /// (`SESSION_ALREADY_OWNED`), and `unregisterOwner`/disconnect
    /// cleanup releases the session with all its seats.
    async fn claim_seat_session(
        &self,
        ctx: &Context<'_>,
        name: SeatSessionName,
        owner: Owner,
    ) -> Result<ClaimSeatSessionResult> {
        let (command, rx) = ControlCommand::claim_seat_session(name, owner);
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(session)) => Ok(ClaimSeatSessionResult::Claimed(SeatSessionClaimed {
                session,
            })),
            Ok(Err(error)) => Ok(ClaimSeatSessionResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the claim reply")),
        }
    }

    /// Releases `owner`'s claim on a seat session - its seats are
    /// removed with it (each emits `SEAT_REMOVED` before
    /// `SESSION_RELEASED`). Rejected when `owner` does not hold the
    /// claim (`SESSION_NOT_OWNED_BY`).
    async fn release_seat_session(
        &self,
        ctx: &Context<'_>,
        name: SeatSessionName,
        owner: Owner,
    ) -> Result<ReleaseSeatSessionResult> {
        let (command, rx) = ControlCommand::release_seat_session(name, owner);
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(session)) => Ok(ReleaseSeatSessionResult::Released(SeatSessionReleased {
                session,
            })),
            Ok(Err(error)) => Ok(ReleaseSeatSessionResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the release reply")),
        }
    }

    /// Adds a seat to a claimed session - marker-backed
    /// (`marker` set, pose derived once an instance binds) or virtual
    /// (`marker: null`, `pose` applied). `owner` must own the
    /// session.
    async fn add_seat(
        &self,
        ctx: &Context<'_>,
        input: AddSeatInput,
        owner: Owner,
    ) -> Result<AddSeatResult> {
        let (command, rx) =
            ControlCommand::add_seat(input.session, owner, input.name, input.marker, input.pose);
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(seat)) => Ok(AddSeatResult::Added(SeatAdded { seat })),
            Ok(Err(error)) => Ok(AddSeatResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the add-seat reply")),
        }
    }

    /// Mutates a seat addressed by its globally unique ID - `null`
    /// input fields keep their value, `clearMarker` turns the seat
    /// virtual. `owner` must own the seat's session.
    async fn update_seat(
        &self,
        ctx: &Context<'_>,
        id: SeatId,
        input: UpdateSeatInput,
        owner: Owner,
    ) -> Result<UpdateSeatResult> {
        let marker = if input.clear_marker.unwrap_or(false) {
            Some(None)
        } else {
            input.marker.map(Some)
        };
        let (command, rx) = ControlCommand::update_seat(id, owner, input.name, marker, input.pose);
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(seat)) => Ok(UpdateSeatResult::Updated(SeatUpdated { seat })),
            Ok(Err(error)) => Ok(UpdateSeatResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the update-seat reply")),
        }
    }

    /// Removes a seat from its session - emits `SEAT_REMOVED`.
    /// `owner` must own the seat's session.
    async fn remove_seat(
        &self,
        ctx: &Context<'_>,
        id: SeatId,
        owner: Owner,
    ) -> Result<RemoveSeatResult> {
        let (command, rx) = ControlCommand::remove_seat(id, owner);
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(seat)) => Ok(RemoveSeatResult::Removed(SeatRemoved { seat })),
            Ok(Err(error)) => Ok(RemoveSeatResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the remove-seat reply")),
        }
    }

    /// Shows or hides the seat overlay on the GUI canvas - ignored on
    /// headless daemons.
    async fn set_seats_visible(&self, ctx: &Context<'_>, visible: bool) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::SetSeatsVisible(visible))
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Removes a dynamically registered pattern by ID.
    async fn unregister_pattern(&self, ctx: &Context<'_>, id: PatternId) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::UnregisterPattern { id })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Removes every pattern and field set owned by `owner`.
    async fn unregister_owner(&self, ctx: &Context<'_>, owner: Owner) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::UnregisterOwner { owner })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Registers an occupancy field set at runtime. The result union
    /// carries the typed rejection - `FIELDS_OVERLAP` exposes the
    /// offending field pair and intersection region (DYNAMIC_PROFILES.md).
    async fn register_field_set(
        &self,
        ctx: &Context<'_>,
        input: RegisterFieldSetInput,
        owner: Option<Owner>,
        lifetime: Option<Lifetime>,
    ) -> Result<RegisterFieldSetResult> {
        let set = FieldSet::from(&input);
        let name = set.name.clone();
        let (command, rx) = ControlCommand::register(
            Registration::FieldSet(set),
            owner,
            lifetime.unwrap_or_default(),
        );
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(RegistrationApplied::FieldSet)) => {
                Ok(RegisterFieldSetResult::Registered(FieldSetRegistered {
                    name,
                }))
            }
            Ok(Ok(_)) => Err(Error::new(
                "device loop returned a mismatched registration result",
            )),
            Ok(Err(error)) => Ok(RegisterFieldSetResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the registration reply")),
        }
    }

    /// Removes a field set by name - also deletes its `fields.d`
    /// store entry (remove means gone for good).
    async fn unregister_field_set(&self, ctx: &Context<'_>, name: FieldSetName) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::UnregisterFieldSet {
                name,
                unpersist: true,
            })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Registers a dead zone at runtime - a blacklisted surface
    /// position suppressing ghost contacts at ingest. `lifetime:
    /// persistent` writes it to the runtime store so it reloads on
    /// daemon start.
    async fn register_dead_zone(
        &self,
        ctx: &Context<'_>,
        input: RegisterDeadZoneInput,
        owner: Option<Owner>,
        lifetime: Option<Lifetime>,
    ) -> Result<RegisterDeadZoneResult> {
        let zone = DeadZone::from(&input);
        let name = zone.name.clone();
        let (command, rx) = ControlCommand::register(
            Registration::DeadZone(zone),
            owner,
            lifetime.unwrap_or_default(),
        );
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(RegistrationApplied::DeadZone)) => {
                Ok(RegisterDeadZoneResult::Registered(DeadZoneRegistered {
                    name,
                }))
            }
            Ok(Ok(_)) => Err(Error::new(
                "device loop returned a mismatched registration result",
            )),
            Ok(Err(error)) => Ok(RegisterDeadZoneResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the registration reply")),
        }
    }

    /// Registers a spell gesture at runtime (SPELLS.md): per-finger
    /// template strokes plus a matching corridor and an arming
    /// declaration. `lifetime: persistent` writes it to `spells.d`
    /// so it reloads on daemon start.
    async fn register_spell(
        &self,
        ctx: &Context<'_>,
        input: RegisterSpellInput,
        owner: Option<Owner>,
        lifetime: Option<Lifetime>,
    ) -> Result<RegisterSpellResult> {
        let spell = Spell::try_from(&input)?;
        let name = spell.name.clone();
        let (command, rx) = ControlCommand::register(
            Registration::Spell(spell),
            owner,
            lifetime.unwrap_or_default(),
        );
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(RegistrationApplied::Spell)) => {
                Ok(RegisterSpellResult::Registered(SpellRegistered { name }))
            }
            Ok(Ok(_)) => Err(Error::new(
                "device loop returned a mismatched registration result",
            )),
            Ok(Err(error)) => Ok(RegisterSpellResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the registration reply")),
        }
    }

    /// Removes a registered spell by name.
    async fn unregister_spell(&self, ctx: &Context<'_>, name: SpellName) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::UnregisterSpell { name })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Registers a handprint at runtime (SPELLS.md's per-user
    /// spells): a named contact constellation a `five-finger-tap`
    /// arming can require. `lifetime: persistent` writes it to
    /// `hands.d` so it reloads on daemon start.
    async fn register_hand_profile(
        &self,
        ctx: &Context<'_>,
        input: RegisterHandProfileInput,
        owner: Option<Owner>,
        lifetime: Option<Lifetime>,
    ) -> Result<RegisterHandProfileResult> {
        let hand = HandProfile::try_from(&input)?;
        let name = hand.name.clone();
        let (command, rx) = ControlCommand::register(
            Registration::HandProfile(hand),
            owner,
            lifetime.unwrap_or_default(),
        );
        ctx.data::<EngineHandle>()?
            .send_command(command)
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        match rx.await {
            Ok(Ok(RegistrationApplied::HandProfile)) => Ok(RegisterHandProfileResult::Registered(
                HandProfileRegistered { name },
            )),
            Ok(Ok(_)) => Err(Error::new(
                "device loop returned a mismatched registration result",
            )),
            Ok(Err(error)) => Ok(RegisterHandProfileResult::Rejected(error.into())),
            Err(_) => Err(Error::new("device loop closed the registration reply")),
        }
    }

    /// Removes a registered handprint by name.
    async fn unregister_hand_profile(&self, ctx: &Context<'_>, name: HandName) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::UnregisterHandProfile { name })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }

    /// Removes a dead zone by name.
    async fn unregister_dead_zone(&self, ctx: &Context<'_>, name: DeadZoneName) -> Result<bool> {
        ctx.data::<EngineHandle>()?
            .send_command(ControlCommand::UnregisterDeadZone {
                name,
                unpersist: true,
            })
            .await
            .map_err(|_| Error::new("control channel closed: device loop is not running"))?;
        Ok(true)
    }
}
