//! Control-command handling shared by the live modes: the drain loop,
//! registration commands, interface spawning and recording status.

use tangible_objects_engine::Engine;
use tangible_objects_engine::FilterProxy;
use tangible_objects_engine::RecordingSession;
use tangible_objects_engine::SPELL_TRAINING_REPETITIONS;
use tangible_objects_model::Lifetime;
use tangible_objects_model::PinCount;
#[cfg(feature = "gui")]
use tangible_objects_model::ProfileFile;
use tangible_objects_model::Registration;
use tangible_objects_model::RegistrationApplied;
use tangible_objects_model::RegistrationError;
use tangible_objects_model::StageName;
use tangible_objects_runtime::ControlCommand;
use tangible_objects_runtime::EngineHandle;
use tangible_objects_runtime::EngineRuntime;
use tangible_objects_runtime::LifecycleEvent;
use tangible_objects_runtime::ProfileInfo;
use tangible_objects_runtime::RecordingStatus;
use tracing::info;
use tracing::warn;

use super::interfaces::Interfaces;
use super::store::persist_registration;
use super::store::save_dead_zones;
use super::store::save_field_sets;
use super::store::save_profile_states;
use super::store::save_spells;
use super::store::unpersist;

/// Drains pending control commands for the live modes - `proxy` carries
/// the filter proxy when the mode owns one (`--filter`, `--gui --filter`)
/// so proxy-scoped commands reach the pipeline instead of only updating
/// display state.
///
/// Called both on device frames and on poll-timeouts so commands are
/// processed while the screen is idle - a queued `StopRecording` flushes the
/// writers immediately instead of waiting for the next touch.
pub(crate) fn drain_control_commands(
    runtime: &mut EngineRuntime,
    recording: &mut Option<RecordingSession>,
    engine: &mut Engine,
    proxy: Option<&mut FilterProxy>,
    device_name: Option<&str>,
) {
    let mut proxy = proxy;
    while let Ok(command) = runtime.try_recv_command() {
        match command {
            ControlCommand::SetFilterMode {
                mode,
                stability,
                stage,
            } => {
                runtime.set_filter_mode(mode);
                if let Some(frames) = stability {
                    runtime.set_filter_stability(frames);
                }
                match proxy.as_deref_mut() {
                    Some(proxy) => {
                        proxy.set_mode(mode, stability, stage.as_ref());
                        runtime.emit_lifecycle(LifecycleEvent::FilterModeChanged(mode));
                        match &stage {
                            Some(stage) => info!("filter mode: {mode} (stage {stage})"),
                            None => info!("filter mode: {mode}"),
                        }
                    }
                    None => warn!(%mode, "filter mode command - only honored in --filter mode"),
                }
            }
            ControlCommand::SetEdgeMargin(margin) => {
                engine.set_edge_margin(margin);
                runtime.set_edge_margin(margin);
                info!(margin = %margin.as_f64(), "edge margin set");
            }
            ControlCommand::SetLegacyMode(mode) => {
                runtime.set_legacy_mode(mode);
                match proxy.as_deref_mut() {
                    Some(proxy) => {
                        proxy.set_legacy_mode(mode);
                        info!(%mode, "legacy mode set");
                    }
                    None => warn!(%mode, "legacy mode command - only honored in --filter mode"),
                }
            }
            ControlCommand::RegisterStage { name } => match proxy.as_deref_mut() {
                Some(proxy) => {
                    if proxy.register_stage(name.clone()) {
                        info!(%name, "stage registered");
                        runtime.emit_lifecycle(LifecycleEvent::StageRegistered { name });
                    }
                }
                None => warn!("stage commands - only honored in --filter mode"),
            },
            ControlCommand::UnregisterStage { name } => match proxy.as_deref_mut() {
                Some(proxy) => {
                    if proxy.unregister_stage(&name) {
                        info!(%name, "stage removed");
                        runtime.emit_lifecycle(LifecycleEvent::StageUnregistered { name });
                    }
                }
                None => warn!("stage commands - only honored in --filter mode"),
            },
            ControlCommand::TrainProfile(name) => {
                runtime.start_training(&name);
                runtime.set_message(Some(format!(
                    "Training '{name}': place the figure and hold still"
                )));
            }
            ControlCommand::TrainSpell {
                name,
                arming,
                repetitions,
            } => {
                engine.start_spell_training(name.clone(), arming, repetitions);
                runtime.set_message(Some(format!(
                    "Spell training '{name}': draw the gesture {}x",
                    repetitions.unwrap_or(SPELL_TRAINING_REPETITIONS)
                )));
            }
            ControlCommand::StartRecording { base_path, label } => {
                if recording.is_some() {
                    warn!("recording already active - StartRecording ignored");
                } else {
                    match RecordingSession::start(
                        base_path.clone(),
                        device_name,
                        engine.calibration().as_ref(),
                        label,
                    ) {
                        Ok(started) => {
                            info!(path = %started.base_path.display(), "recording started");
                            *recording = Some(started);
                            runtime.emit_lifecycle(LifecycleEvent::RecordingStarted);
                        }
                        Err(e) => warn!(error = %e, "recording could not be started"),
                    }
                }
            }
            ControlCommand::StopRecording => match recording.take() {
                Some(stopped) => {
                    let recorded = stopped.recorded_frames();
                    if let Err(e) = stopped.finish() {
                        warn!(error = %e, "recording flush failed");
                    }
                    runtime.emit_lifecycle(LifecycleEvent::RecordingStopped { frames: recorded });
                    info!(%recorded, "recording stopped");
                }
                None => warn!("no recording active - StopRecording ignored"),
            },
            ControlCommand::SetRecordLabel(new_label) => match recording {
                Some(session) => session.set_label(new_label),
                None => warn!("no recording active - SetRecordLabel ignored"),
            },
            ControlCommand::SetCompletion(config) => {
                engine.set_completion(config);
                runtime.set_completion(config);
                runtime.emit_lifecycle(LifecycleEvent::CompletionChanged(config));
                info!(
                    "completion: mode={} radius={} max-missing={} persist={}",
                    config.mode, config.radius_factor, config.max_missing, config.persist
                );
            }
            ControlCommand::ResetMetrics => {
                runtime.reset_metrics();
            }
            ControlCommand::ShowMessage(text) => {
                info!(%text, "message");
                runtime.set_message((!text.is_empty()).then_some(text));
            }
            other => {
                apply_registration(runtime, engine, other);
                // Registrations may introduce or retire scope names and
                // field sets - keep the proxy's pipeline in sync.
                if let Some(proxy) = proxy.as_deref_mut() {
                    sync_stages(runtime, proxy, engine);
                    proxy.set_field_sets(engine.field_sets().to_vec());
                }
            }
        }
    }
}

/// Keeps the proxy's tangible stages in sync with the engine's pattern
/// scopes and reports the changes: a `stage = "name"` profile creates
/// its stage (`StageRegistered`), a scope whose last pattern went away
/// drops the stage with its hysteresis (`StageUnregistered`).
pub(crate) fn sync_stages(runtime: &mut EngineRuntime, proxy: &mut FilterProxy, engine: &Engine) {
    let scopes: std::collections::HashSet<StageName> = engine.stage_scopes().cloned().collect();
    let changes = proxy.sync_scopes(&scopes);
    for scope in changes.registered {
        info!(%scope, "stage registered");
        runtime.emit_lifecycle(LifecycleEvent::StageRegistered { name: scope });
    }
    for scope in changes.unregistered {
        info!(%scope, "stage removed");
        runtime.emit_lifecycle(LifecycleEvent::StageUnregistered { name: scope });
    }
}

/// Applies `Register`/`Unregister*`/`UpdateProfile` control commands to
/// engine and runtime; unrelated commands are logged and ignored.
pub(crate) fn apply_registration(
    runtime: &mut EngineRuntime,
    engine: &mut Engine,
    command: ControlCommand,
) {
    match command {
        ControlCommand::Register {
            registration,
            owner,
            lifetime,
            reply,
        } => {
            let result = match *registration {
                Registration::Pattern(ref profile) => {
                    match engine.add_pattern(profile, owner.clone()) {
                        Ok(id) => {
                            info!(
                                name = %profile.name, %id, ?owner, %lifetime,
                                "profile registered"
                            );
                            // Warn when the new profile's fingerprint is
                            // geometrically close to an existing one - the
                            // phantom surface for partial spawns.
                            if let Some(new_pattern) = engine.patterns().iter().find(|p| p.id == id)
                            {
                                for existing in engine.patterns() {
                                    if existing.id == id {
                                        continue;
                                    }
                                    if let Some(pair) =
                                        tangible_objects_analysis::SimilarityPair::closest(
                                            new_pattern,
                                            existing,
                                        )
                                        && pair.risk != tangible_objects_analysis::MatchRisk::Safe
                                    {
                                        warn!(
                                            a = %pair.a, b = %pair.b,
                                            k = %pair.contact_count,
                                            min_dev_mm = %pair.min_max_deviation.as_f64(),
                                            risk = ?pair.risk,
                                            "profile fingerprint collision risk"
                                        );
                                    }
                                }
                            }
                            runtime.add_profile(ProfileInfo {
                                pattern_id: id,
                                name: profile.name.clone(),
                                num_points: PinCount::new(profile.num_points),
                                points: profile.points.clone().into(),
                                owner: owner.clone(),
                                spawn_on_partial: profile.spawn_on_partial,
                                spawn_stability: profile.spawn_stability,
                                stage: profile.stage.clone(),
                                enabled: profile.enabled,
                            });
                            runtime.emit_lifecycle(LifecycleEvent::ProfileRegistered {
                                pattern_id: id,
                                name: profile.name.clone(),
                                owner,
                            });
                            Ok(RegistrationApplied::Profile(id))
                        }
                        Err(reason) => {
                            warn!(%reason, "profile registration rejected");
                            Err(reason)
                        }
                    }
                }
                Registration::FieldSet(ref set) => {
                    let name = set.name.clone();
                    match engine.add_field_set(set.clone(), owner.clone()) {
                        Ok(()) => {
                            info!(%name, ?owner, %lifetime, "field set registered");
                            runtime.set_field_sets(engine.field_sets().to_vec());
                            runtime.emit_lifecycle(LifecycleEvent::FieldSetRegistered {
                                name: name.clone(),
                                owner: owner.clone(),
                            });
                            Ok(RegistrationApplied::FieldSet)
                        }
                        Err(reason) => {
                            warn!(%reason, "field set rejected");
                            Err(reason)
                        }
                    }
                }
                Registration::DeadZone(ref zone) => {
                    let name = zone.name.clone();
                    match engine.add_dead_zone(zone.clone(), owner.clone()) {
                        Ok(()) => {
                            info!(%name, ?owner, %lifetime, "dead zone registered");
                            runtime.set_dead_zones(engine.dead_zones().to_vec());
                            runtime.emit_lifecycle(LifecycleEvent::DeadZoneRegistered {
                                name: name.clone(),
                                owner: owner.clone(),
                            });
                            Ok(RegistrationApplied::DeadZone)
                        }
                        Err(reason) => {
                            warn!(%reason, "dead zone rejected");
                            Err(reason)
                        }
                    }
                }
                Registration::Spell(ref spell) => {
                    let name = spell.name.clone();
                    match engine.add_spell(spell.clone(), owner.clone()) {
                        Ok(()) => {
                            info!(%name, ?owner, %lifetime, "spell registered");
                            runtime.set_spells(engine.spells().to_vec());
                            runtime.emit_lifecycle(LifecycleEvent::SpellRegistered {
                                name: name.clone(),
                                owner: owner.clone(),
                            });
                            Ok(RegistrationApplied::Spell)
                        }
                        Err(reason) => {
                            warn!(%reason, "spell rejected");
                            Err(reason)
                        }
                    }
                }
                Registration::HandProfile(ref hand) => {
                    let name = hand.name.clone();
                    engine.add_hand(hand.clone(), owner.clone());
                    info!(%name, ?owner, %lifetime, "hand profile registered");
                    runtime.emit_lifecycle(LifecycleEvent::HandProfileRegistered {
                        name: name.clone(),
                        owner: owner.clone(),
                    });
                    Ok(RegistrationApplied::HandProfile)
                }
            };
            if result.is_ok() && lifetime == Lifetime::Persistent {
                persist_registration(&registration);
            }
            let _ = reply.send(result);
        }
        ControlCommand::LookupProfile { profile, reply } => {
            let _ = reply.send(engine.lookup_profile(&profile));
        }
        ControlCommand::ClaimProfile {
            id,
            owner,
            enable,
            reply,
        } => match engine.claim_pattern(id, owner.clone(), enable) {
            Ok(claimed) => {
                info!(%claimed.pattern_id, %claimed.name, ?owner, "profile claimed");
                runtime.set_profile_owner(id, Some(owner));
                runtime.set_profile_enabled(id, claimed.enabled);
                let _ = reply.send(Ok(claimed));
            }
            Err(reason) => {
                warn!(%reason, "profile claim rejected");
                let _ = reply.send(Err(reason));
            }
        },
        ControlCommand::ReleaseProfile {
            id,
            owner,
            disable,
            reply,
        } => match engine.release_pattern(id, &owner, disable) {
            Ok(released) => {
                info!(%released.pattern_id, %released.name, ?owner, "profile released");
                runtime.set_profile_owner(id, None);
                runtime.set_profile_enabled(id, released.enabled);
                let _ = reply.send(Ok(released));
            }
            Err(reason) => {
                warn!(%reason, "profile release rejected");
                let _ = reply.send(Err(reason));
            }
        },
        ControlCommand::UpdateProfile { id, profile } => {
            match engine.update_pattern(id, &profile) {
                Ok(()) => {
                    info!(%id, name = %profile.name, "profile updated");
                    let owner = engine.pattern_owner(id).cloned();
                    runtime.remove_profile(id);
                    runtime.add_profile(ProfileInfo {
                        pattern_id: id,
                        name: profile.name.clone(),
                        num_points: PinCount::new(profile.num_points),
                        points: profile.points.clone().into(),
                        spawn_on_partial: profile.spawn_on_partial,
                        spawn_stability: profile.spawn_stability,
                        owner: owner.clone(),
                        stage: profile.stage.clone(),
                        enabled: profile.enabled,
                    });
                    runtime.emit_lifecycle(LifecycleEvent::ProfileRegistered {
                        pattern_id: id,
                        name: profile.name.clone(),
                        owner,
                    });
                }
                Err(reason) => warn!(%reason, "profile update rejected"),
            }
        }
        ControlCommand::UnregisterPattern { id } => {
            let name = engine
                .patterns()
                .iter()
                .find(|pattern| pattern.id == id)
                .map(|pattern| pattern.name.clone());
            if engine.remove_pattern(id) {
                runtime.remove_profile(id);
                if let Some(name) = name {
                    unpersist("profiles.d", name.as_str());
                }
                runtime.emit_lifecycle(LifecycleEvent::ProfileUnregistered { pattern_id: id });
                info!(%id, "profile removed");
            } else {
                warn!(%id, "profile not found");
            }
        }
        ControlCommand::UnregisterFieldSet {
            name,
            unpersist: also_unpersist,
        } => {
            if engine.remove_field_set(&name) {
                runtime.set_field_sets(engine.field_sets().to_vec());
                if also_unpersist {
                    unpersist("fields.d", name.as_str());
                }
                runtime.emit_lifecycle(LifecycleEvent::FieldSetUnregistered { name: name.clone() });
                info!(%name, "field set removed");
            } else {
                warn!(%name, "field set not found");
            }
        }
        ControlCommand::RenameFieldSet { name, new_name } => {
            match engine.rename_field_set(&name, new_name.clone()) {
                Ok(true) => {
                    runtime.set_field_sets(engine.field_sets().to_vec());
                    // The name is the set's identity - consumers see
                    // an unregister/register pair, like the mutation
                    // itself.
                    runtime.emit_lifecycle(LifecycleEvent::FieldSetUnregistered {
                        name: name.clone(),
                    });
                    runtime.emit_lifecycle(LifecycleEvent::FieldSetRegistered {
                        name: new_name.clone(),
                        owner: engine.field_set_owner(&new_name).cloned(),
                    });
                    info!(%name, %new_name, "field set renamed");
                }
                Ok(false) => warn!(%name, "field set not found"),
                Err(error) => warn!(%name, %error, "field set rename rejected"),
            }
        }
        ControlCommand::SetFieldSetPolicy {
            name,
            policy,
            suppress,
        } => {
            if engine.set_field_set_policy(&name, policy, suppress) {
                runtime.set_field_sets(engine.field_sets().to_vec());
                info!(%name, %policy, %suppress, "field set policy changed");
            } else {
                warn!(%name, "field set not found");
            }
        }
        ControlCommand::PersistFieldSets => {
            let written = save_field_sets(engine);
            info!(written, "field sets persisted");
        }
        ControlCommand::UnregisterDeadZone {
            name,
            unpersist: also_unpersist,
        } => {
            if engine.remove_dead_zone(&name) {
                runtime.set_dead_zones(engine.dead_zones().to_vec());
                if also_unpersist {
                    unpersist("dead_zones.d", name.as_str());
                }
                runtime.emit_lifecycle(LifecycleEvent::DeadZoneUnregistered { name: name.clone() });
                info!(%name, "dead zone removed");
            } else {
                warn!(%name, "dead zone not found");
            }
        }
        ControlCommand::SetDeadZoneEnabled { name, enabled } => {
            if engine.set_dead_zone_enabled(&name, enabled) {
                runtime.set_dead_zones(engine.dead_zones().to_vec());
                info!(%name, %enabled, "dead zone enabled toggled");
            } else {
                warn!(%name, "dead zone not found");
            }
        }
        ControlCommand::SetDeadZoneRadius { name, radius } => {
            if engine.set_dead_zone_radius(&name, radius) {
                runtime.set_dead_zones(engine.dead_zones().to_vec());
                info!(%name, radius = radius.as_f64(), "dead zone resized");
            } else {
                warn!(%name, "dead zone not found");
            }
        }
        ControlCommand::RenameDeadZone { name, new_name } => {
            match engine.rename_dead_zone(&name, new_name.clone()) {
                Ok(true) => {
                    runtime.set_dead_zones(engine.dead_zones().to_vec());
                    // The name is the zone's identity - consumers see
                    // an unregister/register pair, like the mutation
                    // itself.
                    runtime.emit_lifecycle(LifecycleEvent::DeadZoneUnregistered {
                        name: name.clone(),
                    });
                    runtime.emit_lifecycle(LifecycleEvent::DeadZoneRegistered {
                        name: new_name.clone(),
                        owner: engine.dead_zone_owner(&new_name),
                    });
                    info!(%name, %new_name, "dead zone renamed");
                }
                Ok(false) => warn!(%name, "dead zone not found"),
                Err(error) => warn!(%name, %error, "dead zone rename rejected"),
            }
        }
        ControlCommand::PersistDeadZones => {
            let written = save_dead_zones(engine);
            info!(written, "dead zones persisted");
        }
        ControlCommand::UnregisterSpell { name } => {
            if engine.remove_spell(&name) {
                runtime.set_spells(engine.spells().to_vec());
                unpersist("spells.d", name.as_str());
                runtime.emit_lifecycle(LifecycleEvent::SpellUnregistered { name: name.clone() });
                info!(%name, "spell removed");
            } else {
                warn!(%name, "spell not found");
            }
        }
        ControlCommand::SetSpellEnabled { name, enabled } => {
            if engine.set_spell_enabled(&name, enabled) {
                runtime.set_spells(engine.spells().to_vec());
                info!(%name, %enabled, "spell enabled toggled");
            } else {
                warn!(%name, "spell not found");
            }
        }
        ControlCommand::SetSpellCorridor { name, corridor } => {
            if engine.set_spell_corridor(&name, corridor) {
                runtime.set_spells(engine.spells().to_vec());
                info!(%name, corridor = %corridor.as_f64(), "spell corridor set");
            } else {
                warn!(%name, "spell not found");
            }
        }
        ControlCommand::PersistSpells => {
            let written = save_spells(engine);
            info!(written, "spells persisted");
        }
        ControlCommand::UnregisterHandProfile { name } => {
            if engine.remove_hand(&name) {
                unpersist("hands.d", name.as_str());
                runtime
                    .emit_lifecycle(LifecycleEvent::HandProfileUnregistered { name: name.clone() });
                info!(%name, "hand profile removed");
            } else {
                warn!(%name, "hand profile not found");
            }
        }
        ControlCommand::SetProfileEnabled { id, enabled } => {
            if engine.set_pattern_enabled(id, enabled) {
                runtime.set_profile_enabled(id, enabled);
                info!(%id, %enabled, "profile enabled toggled");
            } else {
                warn!(%id, "profile not found");
            }
        }
        ControlCommand::SetProfileColor { id, color } => {
            let _ = engine.set_pattern_color(id, color);
        }
        ControlCommand::SaveProfiles {
            profiles_dir,
            renames,
        } => {
            // Renames first: the file pass matches patterns by their
            // (already renamed) name and moves each file to
            // `<new-name>.toml`, so the old names must be remembered.
            let mut moved = Vec::new();
            for (id, name) in renames {
                let old_name = engine
                    .patterns()
                    .iter()
                    .find(|pattern| pattern.id == id)
                    .map(|pattern| pattern.name.clone());
                match engine.rename_pattern(id, name.clone()) {
                    Ok(()) => {
                        runtime.rename_profile(id, name.clone());
                        if let Some(old_name) = old_name {
                            moved.push((old_name, name));
                        }
                    }
                    Err(reason) => warn!(%reason, %id, "profile rename rejected"),
                }
            }
            let written = save_profile_states(engine, profiles_dir.as_deref(), &moved);
            runtime.set_message(Some(format!("{written} profile(s) saved")));
            info!(%written, "profile states persisted");
        }
        ControlCommand::SetFieldSetEnabled { name, enabled } => {
            if engine.set_field_set_enabled(&name, enabled) {
                runtime.set_field_sets(engine.field_sets().to_vec());
                info!(%name, %enabled, "field set enabled toggled");
            } else {
                warn!(%name, "field set not found");
            }
        }
        ControlCommand::ClaimSeatSession { name, owner, reply } => {
            let _ = reply.send(runtime.claim_seat_session(name, owner));
        }
        ControlCommand::ReleaseSeatSession { name, owner, reply } => {
            let _ = reply.send(runtime.release_seat_session(name, owner));
        }
        ControlCommand::AddSeat(request) => {
            let request = *request;
            let result = match request.marker {
                Some(id) if !engine.patterns().iter().any(|p| p.id == id) => {
                    warn!(%id, name = %request.name, "seat marker profile not found");
                    Err(RegistrationError::MarkerProfileNotFound(id))
                }
                _ => {
                    let result = runtime.add_seat(
                        request.session.clone(),
                        request.owner,
                        request.name.clone(),
                        request.marker,
                        request.pose,
                    );
                    if result.is_ok() {
                        info!(session = %request.session, name = %request.name, marker = ?request.marker, "seat added");
                    }
                    result
                }
            };
            let _ = request.reply.send(result);
        }
        ControlCommand::UpdateSeat(request) => {
            let request = *request;
            let result = match request.marker {
                Some(Some(id)) if !engine.patterns().iter().any(|p| p.id == id) => {
                    warn!(%id, seat = %request.seat, "seat marker profile not found");
                    Err(RegistrationError::MarkerProfileNotFound(id))
                }
                _ => runtime.update_seat(
                    request.seat,
                    request.owner,
                    request.name,
                    request.marker,
                    request.pose,
                ),
            };
            let _ = request.reply.send(result);
        }
        ControlCommand::RemoveSeat { seat, owner, reply } => {
            let _ = reply.send(runtime.remove_seat(seat, owner));
        }
        ControlCommand::UnregisterOwner { owner } => {
            let removed = engine.remove_by_owner(&owner);
            for (id, name) in &removed.patterns {
                runtime.remove_profile(*id);
                unpersist("profiles.d", name.as_str());
                runtime.emit_lifecycle(LifecycleEvent::ProfileUnregistered { pattern_id: *id });
            }
            for (id, name) in &removed.released_patterns {
                info!(%id, %name, %owner, "claimed profile released on owner cleanup");
                runtime.set_profile_owner(*id, None);
                // Cleanup reverts claim-side activation - mirror the
                // engine's resulting enabled state in the snapshot.
                if let Some(pattern) = engine.pattern(*id) {
                    runtime.set_profile_enabled(*id, pattern.enabled);
                }
            }
            for name in &removed.field_sets {
                unpersist("fields.d", name.as_str());
                runtime.emit_lifecycle(LifecycleEvent::FieldSetUnregistered { name: name.clone() });
            }
            for name in &removed.dead_zones {
                unpersist("dead_zones.d", name.as_str());
                runtime.emit_lifecycle(LifecycleEvent::DeadZoneUnregistered { name: name.clone() });
            }
            for name in &removed.spells {
                unpersist("spells.d", name.as_str());
                runtime.emit_lifecycle(LifecycleEvent::SpellUnregistered { name: name.clone() });
            }
            for name in &removed.hands {
                unpersist("hands.d", name.as_str());
                runtime
                    .emit_lifecycle(LifecycleEvent::HandProfileUnregistered { name: name.clone() });
            }
            for session in runtime.remove_seat_sessions_by_owner(&owner) {
                info!(%session.name, %owner, "seat session released on owner cleanup");
            }
            runtime.set_field_sets(engine.field_sets().to_vec());
            runtime.set_dead_zones(engine.dead_zones().to_vec());
            runtime.set_spells(engine.spells().to_vec());
            info!(
                %owner, profiles = removed.patterns.len(), released = removed.released_patterns.len(),
                field_sets = removed.field_sets.len(), dead_zones = removed.dead_zones.len(),
                spells = removed.spells.len(),
                "owner cleaned up"
            );
        }
        ControlCommand::ResetMetrics => runtime.reset_metrics(),
        ControlCommand::ShowMessage(text) => {
            info!(%text, "message");
            runtime.set_message((!text.is_empty()).then_some(text));
        }
        #[cfg(feature = "gui")]
        ControlCommand::SetGuiVisible(visible) => runtime.set_gui_visible(visible),
        ControlCommand::SetDisplayRotation(rotation) => {
            info!(%rotation, "display rotation changed");
            runtime.set_display_rotation(rotation);
        }
        #[cfg(feature = "gui")]
        ControlCommand::SetDeadZonesVisible(visible) => {
            info!(%visible, "dead-zone overlay toggled");
            runtime.set_dead_zones_visible(visible);
        }
        #[cfg(feature = "gui")]
        ControlCommand::SetSpellsVisible(visible) => {
            info!(%visible, "spell overlay toggled");
            runtime.set_spells_visible(visible);
        }
        #[cfg(feature = "gui")]
        ControlCommand::SetBackgroundAlpha(percent) => {
            info!(%percent, "background alpha changed");
            runtime.set_background_alpha(percent);
        }
        #[cfg(feature = "gui")]
        ControlCommand::SetEdgeMarginVisible(visible) => {
            info!(%visible, "edge-margin overlay toggled");
            runtime.set_edge_margin_visible(visible);
        }
        #[cfg(feature = "gui")]
        ControlCommand::SetFieldsVisible(visible) => {
            info!(%visible, "field-set overlay toggled");
            runtime.set_fields_visible(visible);
        }
        #[cfg(feature = "gui")]
        ControlCommand::SetRulerVisible(visible) => {
            info!(%visible, "ruler overlay toggled");
            runtime.set_ruler_visible(visible);
        }
        #[cfg(feature = "gui")]
        ControlCommand::SetGridVisible(visible) => {
            info!(%visible, "grid overlay toggled");
            runtime.set_grid_visible(visible);
        }
        #[cfg(feature = "gui")]
        ControlCommand::SetPositionsVisible(visible) => {
            info!(%visible, "positions overlay toggled");
            runtime.set_positions_visible(visible);
        }
        #[cfg(feature = "gui")]
        ControlCommand::SetSeatsVisible(visible) => {
            info!(%visible, "seat overlay toggled");
            runtime.set_seats_visible(visible);
        }
        #[cfg(feature = "gui")]
        ControlCommand::SetTouchPassthrough(enabled) => {
            info!(%enabled, "touch passthrough toggled");
            runtime.set_touch_passthrough(enabled);
        }
        other => warn!(?other, "command ignored"),
    }
}

/// Advances remote profile training: ticks the runtime's
/// [`TrainingState`][tangible_objects_runtime::TrainingState] with the
/// frame's touches and applies a persistent `Register` once the point
/// set stabilized (capture → `add_pattern` + lifecycle + persist).
pub(crate) fn tick_training(
    runtime: &mut EngineRuntime,
    engine: &mut Engine,
    touches: &[tangible_objects_model::TouchPoint],
) {
    if let Some(profile) = runtime.training_tick(touches) {
        info!(name = %profile.name, "training completed");
        runtime.set_message(None);
        let (command, _rx) =
            ControlCommand::register(Registration::Pattern(profile), None, Lifetime::Persistent);
        apply_registration(runtime, engine, command);
    }
}

/// Advances spell training: picks up the finished spell once the
/// `GestureTracker` collected its repetitions and applies a
/// persistent `Register` (template + corridor → `spells.d`,
/// `SpellRegistered` lifecycle event).
pub(crate) fn tick_spell_training(runtime: &mut EngineRuntime, engine: &mut Engine) {
    if let Some(spell) = engine.take_trained_spell() {
        info!(name = %spell.name, "spell training completed");
        runtime.set_message(None);
        let (command, _rx) =
            ControlCommand::register(Registration::Spell(spell), None, Lifetime::Persistent);
        apply_registration(runtime, engine, command);
    }
}

/// `GuiHooks::register_profile` implementation - registers a
/// completed remote-training capture as a persistent pattern.
/// Only the GUI host calls it (`gui` feature).
#[cfg(feature = "gui")]
pub(crate) fn register_profile_hook(
    runtime: &mut EngineRuntime,
    engine: &mut Engine,
    profile: ProfileFile,
) {
    let (command, _rx) =
        ControlCommand::register(Registration::Pattern(profile), None, Lifetime::Persistent);
    apply_registration(runtime, engine, command);
}

/// Live snapshot of a recording session for the interface-facing status.
pub(crate) fn status_of_session(session: &RecordingSession) -> RecordingStatus {
    RecordingStatus {
        active: true,
        label: session.label().cloned(),
        recorded_frames: session.recorded_frames(),
        dropped_frames: session.dropped_frames(),
        dropped_events: session.dropped_events(),
    }
}

pub(crate) fn spawn_interfaces(handle: &EngineHandle, interfaces: &Interfaces) {
    if let Some(addr) = interfaces.graphql_addr {
        tangible_objects_graphql::spawn(handle.clone(), addr);
        info!(%addr, "GraphQL endpoint listening (http://{addr}/graphql)");
    }
    if interfaces.dbus {
        tangible_objects_dbus::spawn(handle.clone());
        info!(
            bus = tangible_objects_dbus::BUS_NAME,
            path = tangible_objects_dbus::OBJECT_PATH,
            "D-Bus interface listening"
        );
    }
    if let Some(addr) = interfaces.mcp_addr {
        tangible_objects_mcp::spawn_http(handle.clone(), addr);
        info!(%addr, "MCP endpoint listening (http://{addr}/mcp)");
    }
    // The daemon is up once its interfaces are spawned - under
    // `Type=notify` units READY=1 releases `systemctl start`; the
    // datagram is a no-op everywhere else.
    if let Err(error) = smearor_commons_daemon::sd_notify::ready() {
        warn!(%error, "sd_notify READY=1 failed");
    }
}
