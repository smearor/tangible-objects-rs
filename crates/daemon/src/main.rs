//! Command-line entry point of the `tangible-objects` daemon binary.
//!
//! Modes: `--list` (enumerate devices), `--replay` (replay an evtest
//! recording), `--live` (live detection), `--record` (frame + raw recording),
//! `--train` (record a figure profile), `--gui` (GTK visualization,
//! feature-gated).

mod cli;
mod modes;

use std::net::SocketAddr;
use std::path::PathBuf;

use crate::cli::Commands;
use crate::cli::ServiceAction;
use crate::modes::Interfaces;
use clap::CommandFactory;
use clap::Parser;
use miette::IntoDiagnostic;
use miette::Result;
use smearor_commons_daemon::ServiceUnit;
use smearor_commons_geometry::Millimeters;
use tangible_objects_engine::LegacyMode;
#[cfg(feature = "gui")]
use tangible_objects_gtk::BackgroundAlpha;
#[cfg(feature = "gui")]
use tangible_objects_gtk::GuiHooks;
#[cfg(feature = "gui")]
use tangible_objects_gtk::GuiOptions;
#[cfg(feature = "gui")]
use tangible_objects_gtk::run_gui;
use tangible_objects_model::CompletionConfig;
use tangible_objects_model::CompletionMode;
use tangible_objects_model::DetectionConfig;
use tangible_objects_model::DisplayRotation;
use tangible_objects_model::FilterMode;
use tangible_objects_model::RecordLabel;
use tangible_objects_model::Region;
use tracing::info;

/// Parses a `--legacy` value - `LegacyMode`'s `Err` is `()`, which clap
/// cannot render, so the message is supplied here.
fn parse_legacy(value: &str) -> std::result::Result<LegacyMode, String> {
    value
        .parse()
        .map_err(|_| "must be one of: auto, always, never".to_string())
}

/// Capacitive touch-figure prototype - detection, recording and
/// analysis of tangible figures on multitouch surfaces.
///
/// Exactly one mode flag selects the action; all other options
/// configure it. `--record` is ambiguous: alone it is a mode of its
/// own, next to `--live`/`--replay` it is a modifier. `--gui` combines
/// with `--filter` for the full setup (proxy + visualization).
#[derive(Parser)]
#[command(name = "tangible-objects", version, about)]
struct Cli {
    /// Replay an evtest recording
    #[arg(long, group = "mode")]
    replay: bool,
    /// Live from an input device
    #[arg(long, group = "mode")]
    live: bool,
    /// List input devices
    #[arg(long, group = "mode")]
    list: bool,
    /// Record and save a profile (requires --name)
    #[arg(long, group = "mode")]
    train: bool,
    /// GTK fullscreen visualization (gui feature); combinable with
    /// --filter to run the suppression proxy inside the GUI's device
    /// loop (the documented "full setup")
    #[cfg(feature = "gui")]
    #[arg(long, conflicts_with_all = ["replay", "live", "list", "train", "analyze", "similarity", "export_dataset", "convert_device", "record"])]
    gui: bool,
    /// Start the GUI hidden (window stays closed until enabled via an
    /// interface: set_gui_visible / setGuiVisible / set_gui_visible MCP)
    #[cfg(feature = "gui")]
    #[arg(long, requires = "gui")]
    headless: bool,
    /// Filter proxy: grab + uinput clone, tangibles suppressed;
    /// combined with --gui the proxy runs inside the GUI's device loop
    #[arg(long, group = "mode")]
    filter: bool,
    /// Analyze a recording (phase 2+3)
    #[arg(long, group = "mode", value_name = "recording.jsonl")]
    analyze: Option<PathBuf>,
    /// Analyze profile similarity / collision surface
    #[arg(long, group = "mode", value_name = "profiles-dir")]
    similarity: Option<PathBuf>,
    /// Export a labeled dataset (phase 3)
    #[arg(long, group = "mode", value_name = "recording.jsonl")]
    export_dataset: Option<PathBuf>,
    /// Convert an evtest recording to another device profile
    #[arg(long, group = "mode", value_name = "in.evtest")]
    convert_device: Option<PathBuf>,

    /// evdev device (default: auto-detect via device registry)
    #[arg(long, value_name = "/dev/input/eventX")]
    device: Option<String>,
    /// Input file for --replay
    #[arg(long, value_name = "file")]
    file: Option<PathBuf>,
    /// Profile directory
    #[arg(long, value_name = "dir")]
    profiles: Option<String>,
    /// Figure name (for --train)
    #[arg(long)]
    name: Option<String>,
    /// Pattern-matching tolerance in mm (default: 30.0)
    #[arg(long, value_name = "mm")]
    tolerance: Option<f64>,
    /// Recording base: <base>.jsonl + <base>.evtest; as a --filter
    /// modifier it produces <base>.evtest (input) + <base>.out.evtest
    /// (the OS-visible stream after suppression) instead
    #[arg(long, value_name = "base")]
    record: Option<PathBuf>,
    /// Ground-truth label for --record
    #[arg(long)]
    record_label: Option<String>,
    /// JSON report file for --similarity
    #[arg(long, requires = "similarity", value_name = "file")]
    similarity_json: Option<PathBuf>,
    /// Do not import kernel MT slot state at startup (contacts open
    /// before the daemon starts stay invisible)
    #[arg(long)]
    no_import_slots: bool,
    /// Target profile or TOML file for --convert-device
    #[arg(long, value_name = "profile|file.toml")]
    to: Option<String>,
    /// Directory with device profiles (TOML)
    #[arg(long, value_name = "dir")]
    device_profiles: Option<PathBuf>,
    /// GraphQL endpoint (e.g. 127.0.0.1:8080)
    #[arg(long, value_name = "addr")]
    graphql_listen: Option<SocketAddr>,
    /// MCP HTTP endpoint (e.g. 127.0.0.1:8090)
    #[arg(long, value_name = "addr")]
    mcp_listen: Option<SocketAddr>,
    /// D-Bus interface (session bus)
    #[arg(long)]
    dbus: bool,
    /// BTN_TOUCH/ABS_X/Y handling (--filter)
    #[arg(long, value_name = "auto|always|never", value_parser = parse_legacy)]
    legacy: Option<LegacyMode>,
    /// Consecutive match frames before suppression (--filter, default: 2)
    #[arg(long, value_name = "n")]
    stability_frames: Option<u64>,
    /// Drop ghost contacts near the edge (--live/--record/--gui)
    #[arg(long, value_name = "mm")]
    edge_filter_mm: Option<f64>,
    /// Overlay repaint hysteresis (--gui, default: 1.0; tunable in
    /// the parameters card)
    #[arg(long, value_name = "mm")]
    signature_hysteresis_mm: Option<f64>,
    /// Mask a zone (x_min,y_min,x_max,y_max in mm, repeatable;
    /// --filter)
    #[arg(long, value_name = "x0,y0,x1,y1")]
    zone: Vec<Region>,
    /// Load occupancy field sets (TOML file or directory)
    #[arg(long, value_name = "file|dir")]
    fields: Option<String>,
    /// Completion mode (default: match)
    #[arg(long, value_name = "match|exact")]
    completion_mode: Option<CompletionMode>,
    /// Claim radius x tolerance (default: 2.0)
    #[arg(long, value_name = "f")]
    completion_radius: Option<f64>,
    /// Missing pins completion may add (default: 1)
    #[arg(long, value_name = "1|2", value_parser = clap::value_parser!(u32).range(1..=2))]
    completion_max_missing: Option<u32>,
    /// Do not bind claimed slots
    #[arg(long)]
    completion_no_persist: bool,
    /// Incumbent tolerance factor (default 2.0, 1.0 = off)
    #[arg(long, value_name = "f")]
    affinity_factor: Option<f64>,
    /// Contact position smoothing EMA (default 0.6, 0 = off)
    #[arg(long, value_name = "a")]
    smoothing_alpha: Option<f64>,
    /// Display rotation for the GTK canvas (--gui): quarter turns the
    /// evdev positions get before rendering - needed when the desktop
    /// shows the panel rotated (e.g. GNOME portrait on a landscape
    /// touchscreen)
    #[arg(long, value_name = "0|90|180|270")]
    display_rotation: Option<DisplayRotation>,
    /// Canvas background opacity for the GTK window (--gui) in percent:
    /// 100 = opaque (default), lower values let the desktop show
    /// through the black fill - touches and UI stay opaque
    #[arg(long, value_name = "0-100")]
    background_alpha: Option<u8>,
    /// Draw the dead-zone overlay on the GUI canvas (--gui);
    /// `set_dead_zones_visible` toggles it afterwards
    #[arg(long)]
    dead_zones_visible: bool,
    /// Draw the live spell-gesture overlay on the GUI canvas (--gui);
    /// `set_spells_visible` toggles it afterwards (SPELLS.md)
    #[arg(long)]
    spells_visible: bool,
    /// Draw the edge-margin overlay on the GUI canvas (--gui);
    /// `set_edge_margin_visible` toggles it afterwards
    #[arg(long)]
    edge_margin_visible: bool,
    /// Draw the field-set overlay on the GUI canvas (--gui);
    /// `set_fields_visible` toggles it afterwards
    #[arg(long)]
    fields_visible: bool,
    /// Draw the ruler overlay on the GUI canvas (--gui);
    /// `set_ruler_visible` toggles it afterwards
    #[arg(long)]
    ruler_visible: bool,
    /// Draw the grid overlay on the GUI canvas (--gui);
    /// `set_grid_visible` toggles it afterwards
    #[arg(long)]
    grid_visible: bool,
    /// Draw the positions overlay on the GUI canvas (--gui);
    /// `set_positions_visible` toggles it afterwards
    #[arg(long)]
    positions_visible: bool,
    /// Draw the seat overlay on the GUI canvas (--gui);
    /// `set_seats_visible` toggles it afterwards
    /// (TANGIBLE_OBJECTS_TABLE_TOP_SEAT.md)
    #[arg(long)]
    seats_visible: bool,
    /// Let touch events pass through the GTK window to the desktop
    /// beneath, except where GUI elements are hit (--gui, Wayland
    /// only); `set_touch_passthrough` toggles it afterwards
    #[arg(long)]
    touch_passthrough: bool,
    /// Suppression policy the GUI displays and the proxy applies
    /// (honored in --filter mode)
    #[arg(long, value_name = "off|immediate|gated|guarded|tangibles-only")]
    filter_mode: Option<FilterMode>,

    /// Service management commands - run instead of a detection mode,
    /// never alongside one (the daemon does not start).
    #[command(subcommand)]
    command: Option<Commands>,
}

fn main() -> Result<()> {
    // `Err` only means a subscriber is already installed (embedded
    // contexts) - non-fatal, keep the existing one.
    if let Err(error) = smearor_commons_daemon::init_tracing(None) {
        eprintln!("tracing init failed: {error}");
    }

    let cli = Cli::parse();

    // Service lifecycle actions never start the daemon - no device,
    // no config, no interfaces.
    if let Some(Commands::Service { action }) = cli.command {
        return run_service_action(action);
    }

    let device_profiles = cli.device_profiles.as_deref();
    let completion = || -> Result<CompletionConfig> {
        let mut config = modes::load_completion();
        if let Some(mode) = cli.completion_mode {
            config.mode = mode;
        }
        if let Some(factor) = cli.completion_radius {
            config.radius_factor = factor;
        }
        if let Some(missing) = cli.completion_max_missing {
            config.max_missing = missing;
        }
        if cli.completion_no_persist {
            config.persist = false;
        }
        if let Some(factor) = cli.affinity_factor {
            config.affinity_factor = factor.into();
        }
        if let Some(alpha) = cli.smoothing_alpha {
            config.smoothing_alpha = alpha.into();
        }
        Ok(config)
    };
    let detection_config = |completion| -> Result<DetectionConfig> {
        Ok(DetectionConfig {
            edge: cli.edge_filter_mm.map(Millimeters::new),
            fields: modes::load_field_sets(cli.fields.as_deref()),
            completion,
            zones: cli.zone.clone(),
            dead_zones: modes::load_dead_zones(),
            spells: modes::load_spells(),
            hands: modes::load_hands(),
            import_slots: !cli.no_import_slots,
        })
    };
    let interfaces = || -> Result<Interfaces> {
        Ok(Interfaces {
            graphql_addr: cli.graphql_listen,
            dbus: cli.dbus,
            mcp_addr: cli.mcp_listen,
        })
    };

    if let Some(path) = &cli.analyze {
        return modes::run_analyze(path, cli.profiles.as_deref());
    }
    if let Some(dir) = &cli.similarity {
        return modes::run_similarity(dir, cli.similarity_json.as_deref());
    }
    if let Some(path) = &cli.export_dataset {
        return modes::run_export_dataset(path);
    }
    if let Some(input) = &cli.convert_device {
        let target = cli.to.clone().ok_or_else(|| {
            miette::miette!(
                "Usage: tangible-objects --convert-device <in.evtest> --to <profile|file.toml>"
            )
        })?;
        return modes::run_convert_device(input, &target, device_profiles);
    }
    if cli.replay {
        let path = cli.file.as_deref().ok_or_else(|| {
            miette::miette!("Usage: tangible-objects --replay --file <evtest-file>")
        })?;
        let patterns = modes::load_patterns(cli.profiles.as_deref());
        return modes::run_replay(
            path,
            (&patterns).into(),
            cli.record.as_deref(),
            cli.record_label.map(RecordLabel::new),
        );
    }
    #[cfg(feature = "gui")]
    if cli.gui {
        // The GUI's device loop owns the engine; --filter adds the
        // grab + uinput suppression surface to the same loop.
        let dev = modes::resolve_device(cli.device, device_profiles)?;
        return run_gui_mode(
            &dev.to_string_lossy(),
            cli.profiles.as_deref(),
            device_profiles.map(PathBuf::from),
            detection_config(completion()?)?,
            GuiOptions {
                visible: !cli.headless,
                rotation: cli.display_rotation.unwrap_or_default(),
                background_alpha: cli
                    .background_alpha
                    .map(BackgroundAlpha::from_percent)
                    .unwrap_or_default(),
                dead_zones_visible: cli.dead_zones_visible,
                spells_visible: cli.spells_visible,
                edge_margin_visible: cli.edge_margin_visible,
                fields_visible: cli.fields_visible,
                ruler_visible: cli.ruler_visible,
                grid_visible: cli.grid_visible,
                positions_visible: cli.positions_visible,
                seats_visible: cli.seats_visible,
                touch_passthrough: cli.touch_passthrough,
                filter_mode: cli.filter_mode.unwrap_or_default(),
                signature_hysteresis: cli
                    .signature_hysteresis_mm
                    .map(Millimeters::new)
                    .unwrap_or(tangible_objects_gtk::DEFAULT_SIGNATURE_HYSTERESIS),
                proxy: cli.filter.then(|| tangible_objects_gtk::ProxyOptions {
                    stability: cli
                        .stability_frames
                        .map(tangible_objects_model::FrameCount::new),
                    legacy: cli.legacy,
                }),
            },
            interfaces()?,
        );
    }
    if cli.filter {
        // Filter proxy: grab the real device and re-emit non-tangible
        // events on a uinput clone (FILTER_PROXY_VIRTUAL.md).
        let dev = modes::resolve_device(cli.device, device_profiles)?;
        let patterns = modes::load_patterns(cli.profiles.as_deref());
        return modes::run_filter(
            &dev,
            (&patterns).into(),
            interfaces()?,
            cli.stability_frames
                .map(tangible_objects_model::FrameCount::new),
            cli.legacy,
            detection_config(completion()?)?,
            device_profiles,
            cli.record.as_deref(),
        );
    }
    if cli.train {
        let dev = modes::resolve_device(cli.device, device_profiles)?;
        let fig_name = cli
            .name
            .ok_or_else(|| miette::miette!("Usage: tangible-objects --train --name <name>"))?;
        let tol = Millimeters::new(cli.tolerance.unwrap_or(30.0));
        return modes::run_train(
            &dev,
            &fig_name,
            tol,
            cli.profiles.as_deref(),
            device_profiles,
            !cli.no_import_slots,
        );
    }
    if cli.list {
        modes::list_devices();
        return Ok(());
    }
    if cli.live || cli.record.is_some() {
        // Without --device, auto-detect a known touchscreen by
        // vendor:product (builtin + --device-profiles registry).
        let path = modes::resolve_device(cli.device, device_profiles)?;
        let patterns = modes::load_patterns(cli.profiles.as_deref());
        return match &cli.record {
            Some(base) => modes::run_record(
                &path,
                base,
                cli.record_label.map(RecordLabel::new),
                (&patterns).into(),
                interfaces()?,
                detection_config(completion()?)?,
                device_profiles,
            ),
            None => modes::run_live(
                &path,
                (&patterns).into(),
                interfaces()?,
                detection_config(completion()?)?,
                device_profiles,
            ),
        };
    }

    // No mode selected - clap already covers --help; bare invocation
    // prints the same text.
    Cli::command().print_help().into_diagnostic()?;
    println!();
    Ok(())
}

/// Installs or removes the `tangible-objectsd` systemd user service -
/// the daemon does not start on this path.
///
/// The unit runs `--filter --gui --headless` with the auto-detected
/// touchscreen: suppression + all interfaces up, window hidden until
/// `set_gui_visible` is sent over GraphQL/D-Bus/MCP. `Type=notify` and
/// `WatchdogSec=30s` stay enabled: the device loop feeds
/// `sd_notify::PollWatchdog` per iteration and `spawn_interfaces`
/// reports `READY=1` once the interfaces are up.
fn run_service_action(action: ServiceAction) -> Result<()> {
    let mut unit = ServiceUnit::new("tangible-objectsd", "tangible objects detection daemon");
    unit.exec_args = vec![
        "--filter".to_string(),
        "--gui".to_string(),
        "--headless".to_string(),
        "--dbus".to_string(),
        "--graphql-listen".to_string(),
        "0.0.0.0:8080".to_string(),
        "--mcp-listen".to_string(),
        "0.0.0.0:8090".to_string(),
    ];
    // The filter proxy needs the physical device (input) and the
    // uinput clone - filtered to groups that exist locally, an
    // unresolvable group fails the service outright (216/GROUP).
    unit.supplementary_groups = existing_groups(&["input", "uinput"]);
    match action {
        ServiceAction::Install { now } => {
            let path = unit.install(now).into_diagnostic()?;
            info!("installed {}", path.display());
        }
        ServiceAction::Uninstall => {
            unit.uninstall().into_diagnostic()?;
            info!("uninstalled {}", unit.service_name());
        }
    }
    Ok(())
}

/// Filters `candidates` down to groups that exist in `/etc/group` -
/// `SupplementaryGroups=` fails the whole service when a group is
/// unknown (systemd exit 216/GROUP), and `uinput` only exists where
/// the udev rule from book/proxy/setup.md was applied. An unreadable
/// `/etc/group` keeps the candidates: the system is already broken
/// and the 216 is then deserved.
fn existing_groups(candidates: &[&str]) -> Vec<String> {
    let Ok(group_db) = std::fs::read_to_string("/etc/group") else {
        return candidates.iter().map(ToString::to_string).collect();
    };
    let known: std::collections::HashSet<&str> = group_db
        .lines()
        .filter_map(|line| line.split(':').next())
        .collect();
    candidates
        .iter()
        .filter(|name| known.contains(**name))
        .map(ToString::to_string)
        .collect()
}

/// Runs the GTK visualization (feature `gui`).
#[cfg(feature = "gui")]
fn run_gui_mode(
    dev: &str,
    profiles_dir: Option<&str>,
    device_profiles: Option<PathBuf>,
    config: DetectionConfig,
    options: GuiOptions,
    interfaces: Interfaces,
) -> Result<()> {
    // The GTK main loop cannot poll a shutdown flag - the waiter thread
    // exits the process on SIGTERM/SIGINT after sending STOPPING=1.
    smearor_commons_daemon::spawn_shutdown_exit();
    // Daemon plumbing flows into the embedded GUI as injected hooks -
    // the gtk crate links engine/model/runtime, never the daemon. The
    // evdev thread's poll loop feeds the watchdog through the closure.
    let mut watchdog = smearor_commons_daemon::sd_notify::PollWatchdog::new();
    let hooks = GuiHooks {
        spawn_interfaces: Box::new(move |handle| modes::spawn_interfaces(handle, &interfaces)),
        drain_control_commands: modes::drain_control_commands,
        sync_stages: modes::sync_stages,
        feed_watchdog: Box::new(move || {
            watchdog.feed();
        }),
        status_of_session: modes::status_of_session,
        effective_calibration: modes::effective_calibration,
        register_profile: modes::register_profile_hook,
    };
    run_gui(
        dev.to_string(),
        profiles_dir.map(str::to_string),
        modes::load_patterns(profiles_dir),
        device_profiles,
        config,
        options,
        hooks,
    );
    Ok(())
}
