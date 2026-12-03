//! Filter-proxy mode (FILTER_PROXY_VIRTUAL.md).

use std::collections::HashMap;
use std::collections::HashSet;
use std::io::Write;
use std::path::Path;

use miette::IntoDiagnostic;
use miette::Result;
use tangible_objects_engine::Engine;
use tangible_objects_engine::LegacyMode;
use tangible_objects_engine::Pipeline;
use tangible_objects_engine::SPELL_TRAINING_REPETITIONS;
use tangible_objects_engine::TouchDevice;
use tangible_objects_engine::VirtualTouchscreen;
use tangible_objects_model::CompletionMode;
use tangible_objects_model::FrameCount;
use tangible_objects_model::PatternSet;
use tangible_objects_model::RawEvent;
use tangible_objects_model::SlotSet;
use tangible_objects_model::StageName;
use tangible_objects_runtime::ControlCommand;
use tangible_objects_runtime::DeviceInfo;
use tangible_objects_runtime::EngineRuntime;
use tangible_objects_runtime::LifecycleEvent;
use tangible_objects_runtime::ProfileInfo;

use super::control::apply_registration;
use super::control::spawn_interfaces;
use super::control::tick_spell_training;
use super::control::tick_training;
use super::interfaces::Interfaces;
use super::proxy_recording::ProxyRecording;
use super::setup::effective_calibration;
use smearor_commons_daemon::ShutdownFlag;
use smearor_commons_daemon::sd_notify::PollWatchdog;
use tangible_objects_model::DetectionConfig;
use tracing::error;
use tracing::info;
use tracing::warn;

/// Filter-proxy mode (FILTER_PROXY_VIRTUAL.md): grabs the real device and
/// re-emits its event stream on a uinput clone, minus the slots a matched
/// tangible occupies.
///
/// Only exact matches suppress - partial candidates carry a widened
/// tolerance that would eat finger touches resembling a profile. A matched
/// slot stays suppressed across transient match loss until its tracking
/// contact ends or the filter's hysteresis expires (Figur7/8-style flappy
/// pins must not leak to the OS). `SetFilterMode` control commands switch
/// the suppression policy live (off/immediate/gated/guarded).
#[allow(clippy::too_many_arguments)]
pub fn run_filter(
    path: &Path,
    patterns: PatternSet<'_>,
    interfaces: Interfaces,
    stability: Option<FrameCount>,
    legacy: Option<LegacyMode>,
    config: DetectionConfig,
    device_profiles: Option<&Path>,
    record_base: Option<&Path>,
) -> Result<()> {
    let mut device = TouchDevice::open(path).into_diagnostic()?;
    if config.import_slots {
        device.queue_state_import();
    }
    info!(device = %path.display(), "filter proxy");
    if let Some(name) = device.name() {
        info!("device: {name}");
    }

    let mut engine = Engine::new(patterns.to_vec());
    let calibration = effective_calibration(&device, device_profiles);
    if let Some(cal) = calibration {
        info!(
            "calibration: X={:.1} units/mm, Y={:.1} units/mm",
            cal.x_res, cal.y_res
        );
        engine.set_calibration(cal);
    }
    if let Some(mm) = config.edge {
        engine.set_edge_margin(mm);
        info!("edge filter: {mm} mm");
    }
    engine.set_fields(config.fields);
    engine.set_dead_zones(config.dead_zones);
    engine.set_spells(config.spells);
    engine.set_hands(config.hands);
    engine.set_completion(config.completion);

    let mut virtual_device = VirtualTouchscreen::create(device.inner()).into_diagnostic()?;
    // `--record <base>` starts the paired input/output capture at
    // startup; `StartRecording`/`StopRecording` control commands do
    // the same at runtime (MCP/GraphQL/D-Bus).
    let mut proxy_recording = record_base
        .map(|base| ProxyRecording::start(base, device.name(), engine.calibration().as_ref(), None))
        .transpose()
        .into_diagnostic()?;
    device.grab().into_diagnostic()?;
    info!("EVIOCGRAB active - all events flow through the proxy");
    info!("uinput clone created - tangibles are suppressed");
    info!("Ctrl+C to quit\n");

    let profiles: Vec<ProfileInfo> = patterns.iter().map(ProfileInfo::from).collect();
    let (mut runtime, handle) = EngineRuntime::new(Vec::new(), profiles);
    runtime.set_completion(config.completion);
    runtime.set_field_sets(engine.field_sets().to_vec());
    runtime.set_dead_zones(engine.dead_zones().to_vec());
    runtime.set_spells(engine.spells().to_vec());
    spawn_interfaces(&handle, &interfaces);
    // Report the calibration the engine actually uses (profile override
    // applied), not the firmware-reported one - clients size their field
    // sets from these millimeter bounds.
    runtime.set_device_info(DeviceInfo::of(device.name(), engine.calibration().as_ref()));
    runtime.set_recording_status(proxy_recording.as_ref().map(ProxyRecording::status));

    let mut pipeline = Pipeline::new();
    // Edge ghosts leak to the virtual device unless suppressed - the
    // edge stage drops contacts inside the margin (the engine still
    // filters them from matching via `set_edge_margin` above).
    if let (Some(margin), Some(cal)) = (config.edge, calibration) {
        pipeline.push_edge_stage(margin, cal.surface_region());
    }
    if !config.zones.is_empty() {
        pipeline.push_zone_stage(config.zones.clone());
        info!("zone masking: {} region(s)", config.zones.len());
    }
    // A stage exists per scope tagged on any pattern - lazily kept in
    // sync as registrations introduce new scope names.
    sync_stages(&mut runtime, &mut pipeline, &engine);
    // `suppress`-flagged field sets live in the pipeline's field stage.
    pipeline.set_field_sets(engine.field_sets().to_vec());
    if let Some(gate) = stability {
        pipeline.set_mode(
            tangible_objects_model::FilterMode::default(),
            Some(gate),
            None,
        );
        info!("stability gate: {gate} frames");
    }
    if let Some(legacy_mode) = legacy {
        pipeline.set_legacy_mode(legacy_mode);
        info!("legacy events (BTN_TOUCH/ABS_X/Y): {legacy_mode}");
    }
    let mut frame: u64 = 0;
    let device_fd = device.as_raw_fd();
    let shutdown = ShutdownFlag::spawn();
    let mut watchdog = PollWatchdog::new();
    loop {
        if shutdown.is_set() {
            info!("shutdown signal received - filter loop exits");
            break;
        }
        watchdog.feed();
        // Commands run on every loop turn - including poll timeouts - so a
        // queued SetFilterMode applies while the device is idle.
        while let Ok(command) = runtime.try_recv_command() {
            match command {
                ControlCommand::SetFilterMode {
                    mode,
                    stability,
                    stage,
                } => {
                    pipeline.set_mode(mode, stability, stage.as_ref());
                    runtime.set_filter_mode(mode);
                    if let Some(frames) = stability {
                        runtime.set_filter_stability(frames);
                    }
                    runtime.emit_lifecycle(LifecycleEvent::FilterModeChanged(mode));
                    match &stage {
                        Some(stage) => info!("filter mode: {mode} (stage {stage})"),
                        None => info!("filter mode: {mode}"),
                    }
                }
                ControlCommand::SetEdgeMargin(margin) => {
                    engine.set_edge_margin(margin);
                    runtime.set_edge_margin(margin);
                    info!(margin = %margin.as_f64(), "edge margin set");
                }
                ControlCommand::SetLegacyMode(mode) => {
                    pipeline.set_legacy_mode(mode);
                    runtime.set_legacy_mode(mode);
                    info!(%mode, "legacy mode set");
                }
                ControlCommand::RegisterStage { name } => {
                    if pipeline.register_stage(name.clone()) {
                        info!(%name, "stage registered");
                        runtime.emit_lifecycle(LifecycleEvent::StageRegistered { name });
                    }
                }
                ControlCommand::UnregisterStage { name } => {
                    if pipeline.unregister_stage(&name) {
                        info!(%name, "stage removed");
                        runtime.emit_lifecycle(LifecycleEvent::StageUnregistered { name });
                    }
                }
                ControlCommand::SetCompletion(config) => {
                    engine.set_completion(config);
                    runtime.set_completion(config);
                    runtime.emit_lifecycle(LifecycleEvent::CompletionChanged(config));
                    info!(
                        "completion: mode={} radius={} max-missing={} persist={}",
                        config.mode, config.radius_factor, config.max_missing, config.persist
                    );
                }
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
                    if proxy_recording.is_some() {
                        warn!("recording already active - StartRecording ignored");
                    } else {
                        match ProxyRecording::start(
                            &base_path,
                            device.name(),
                            engine.calibration().as_ref(),
                            label,
                        ) {
                            Ok(recording) => {
                                runtime.set_recording_status(Some(recording.status()));
                                proxy_recording = Some(recording);
                                runtime.emit_lifecycle(LifecycleEvent::RecordingStarted);
                            }
                            Err(e) => warn!(error = %e, "recording could not be started"),
                        }
                    }
                }
                ControlCommand::StopRecording => match proxy_recording.take() {
                    Some(recording) => {
                        let frames = recording.frames();
                        if let Err(e) = recording.finish() {
                            warn!(error = %e, "recording flush failed");
                        }
                        runtime.set_recording_status(None);
                        runtime.emit_lifecycle(LifecycleEvent::RecordingStopped { frames });
                        info!(%frames, "proxy recording stopped");
                    }
                    None => warn!("no recording active - StopRecording ignored"),
                },
                ControlCommand::SetRecordLabel(label) => match &mut proxy_recording {
                    Some(recording) => {
                        recording.set_label(label);
                        runtime.set_recording_status(Some(recording.status()));
                    }
                    None => warn!("no recording active - SetRecordLabel ignored"),
                },
                other => {
                    apply_registration(&mut runtime, &mut engine, other);
                    // Registrations may introduce or retire scope names
                    // and field sets - keep the pipeline in sync.
                    sync_stages(&mut runtime, &mut pipeline, &engine);
                    pipeline.set_field_sets(engine.field_sets().to_vec());
                }
            }
        }

        let mut pfd = libc::pollfd {
            fd: device_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut pfd, 1, 250) };
        if ready < 0 {
            if unsafe { *libc::__errno_location() } == libc::EINTR {
                continue;
            }
            error!("poll error - filter loop exits");
            break;
        }
        if ready == 0 {
            // Interfaces (GraphQL/D-Bus/MCP) still see the live state
            // while the device idles - same wake-up path as --live.
            runtime.publish_snapshot(engine.touches(), engine.tracked());
            continue;
        }

        let events = match device.fetch_events() {
            Ok(events) => events,
            Err(e) => {
                error!(error = %e, "device read failed - filter loop exits");
                break;
            }
        };
        for raw in events {
            if let Some(recording) = &proxy_recording {
                recording.record_in(&raw);
            }
            let engine_frame = engine.process(&raw);
            pipeline.push(raw);
            let Some(engine_frame) = engine_frame else {
                continue;
            };
            frame += 1;
            // Feed the interface-visible engine state: the set tracker
            // generates field events and snapshots carry touches,
            // tangibles, metrics and the device calibration.
            runtime.publish(&engine_frame, engine.tracked());

            // Exact matches always suppress; under CompletionMode::Exact a
            // completed partial suppresses its matched *and* claimed slots.
            // Scoped by stage: a match of a `stage = "x"` pattern feeds
            // only that stage's classification (EVENT_PIPELINE.md).
            let completion_exact = engine.completion().mode == CompletionMode::Exact;
            let mut scoped: HashMap<Option<StageName>, SlotSet> = HashMap::new();
            for matched in &engine_frame.matches {
                if !matched.is_partial()
                    || (completion_exact && !matched.claimed_indices.is_empty())
                {
                    let scope = engine
                        .pattern(matched.pattern_id)
                        .and_then(|pattern| pattern.stage.clone());
                    scoped.entry(scope).or_default().extend(
                        matched
                            .all_indices()
                            .map(|index| engine_frame.touches[index].slot),
                    );
                }
            }
            // Spell gesture contacts are withheld like matched
            // tangible slots - a stroke in progress never reaches the
            // virtual device (SPELLS.md's state-gated suppression).
            scoped
                .entry(None)
                .or_default()
                .extend(engine_frame.gesture_slots.iter().copied());
            // `suppress`-enabled field sets suppress via the pipeline's
            // field stage (SINGLE_CONTACT_FIELD.md) - the daemon merge is
            // gone.
            let out = pipeline.finish_scoped(
                &scoped,
                (&engine_frame.touches).into(),
                &engine_frame.consumed_slots,
            );
            virtual_device.emit(&out).into_diagnostic()?;
            if let Some(recording) = &mut proxy_recording {
                recording.record_out(out.iter().map(RawEvent::from));
                runtime.set_recording_status(Some(recording.status()));
            }
            // The real suppression view is the union across all pipeline
            // stages - including the stateless edge/zone/field stages,
            // which `scoped` alone does not cover.
            let suppressed = pipeline.suppressed_slots().count();

            // A completed capture registers the profile persistently -
            // its stage scope may need the pipeline sync.
            tick_training(&mut runtime, &mut engine, &engine_frame.touches);
            tick_spell_training(&mut runtime, &mut engine);
            sync_stages(&mut runtime, &mut pipeline, &engine);

            let forwarded = engine_frame.touches.len().saturating_sub(suppressed);
            print!(
                "\rFrame {frame} | {} touch | {} figure | {} suppressed | {} forwarded | {} sets | {} fields | {} occupied | {} dead zones | {} filtered     ",
                engine_frame.touches.len(),
                engine_frame.matches.len(),
                suppressed,
                forwarded,
                engine.field_set_count(),
                engine.field_count(),
                engine.occupied_field_count(),
                engine.dead_zones().len(),
                engine.dead_zone_filtered(),
            );
            std::io::stdout().flush().ok();
        }
    }
    if let Some(recording) = proxy_recording
        && let Err(error) = recording.finish()
    {
        error!(%error, "proxy recording could not be finalized");
    }
    Ok(())
}

/// Keeps the pipeline's tangible stages in sync with the engine's
/// pattern scopes and reports the changes: a `stage = "name"` profile
/// creates its stage (`StageRegistered`), a scope whose last pattern
/// went away drops the stage with its hysteresis (`StageUnregistered`).
fn sync_stages(runtime: &mut EngineRuntime, pipeline: &mut Pipeline, engine: &Engine) {
    let scopes: HashSet<StageName> = engine.stage_scopes().cloned().collect();
    let changes = pipeline.sync_scopes(&scopes);
    for scope in changes.registered {
        info!(%scope, "stage registered");
        runtime.emit_lifecycle(LifecycleEvent::StageRegistered { name: scope });
    }
    for scope in changes.unregistered {
        info!(%scope, "stage removed");
        runtime.emit_lifecycle(LifecycleEvent::StageUnregistered { name: scope });
    }
}
