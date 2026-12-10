//! File-backed defaults for the daemon's options -
//! `~/.config/tangible-objects/config.toml`, or `--config <path>`.
//! CLI flags always win; the file only fills unset values. Mode
//! flags (`--live`, `--filter`, `--gui`, `--record`, ...) are not
//! configurable - the file covers the knobs only.

use std::net::SocketAddr;
use std::path::Path;
use std::path::PathBuf;

use miette::IntoDiagnostic;
use miette::Result;
use serde::Deserialize;
use smearor_commons_xdg::AppDirs;
use tangible_objects_engine::LegacyMode;
use tangible_objects_model::CompletionMode;
use tangible_objects_model::DisplayRotation;
use tangible_objects_model::FilterMode;
use tangible_objects_model::Region;
use tracing::info;

use crate::Cli;

/// Option defaults from `config.toml`. Every key spells like the CLI
/// flag (`edge-filter-mm = 5`, `touch-passthrough = true`); enum
/// values keep the CLI spellings (`filter-mode = "guarded"`).
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct DaemonConfig {
    device: Option<String>,
    profiles: Option<String>,
    device_profiles: Option<PathBuf>,
    fields: Option<String>,
    tolerance: Option<f64>,
    graphql_listen: Option<SocketAddr>,
    mcp_listen: Option<SocketAddr>,
    dbus: bool,
    legacy: Option<String>,
    stability_frames: Option<u64>,
    edge_filter_mm: Option<f64>,
    signature_hysteresis_mm: Option<f64>,
    zone: Vec<Region>,
    filter_mode: Option<String>,
    completion_mode: Option<String>,
    completion_radius: Option<f64>,
    completion_max_missing: Option<u32>,
    completion_no_persist: bool,
    affinity_factor: Option<f64>,
    smoothing_alpha: Option<f64>,
    no_import_slots: bool,
    display_rotation: Option<String>,
    background_alpha: Option<u8>,
    dead_zones_visible: bool,
    spells_visible: bool,
    edge_margin_visible: bool,
    fields_visible: bool,
    ruler_visible: bool,
    grid_visible: bool,
    positions_visible: bool,
    seats_visible: bool,
    touch_passthrough: bool,
    #[cfg(feature = "gui")]
    headless: bool,
}

/// The config file name inside the app's config dir
/// (`~/.config/tangible-objects/`).
const CONFIG_FILE_NAME: &str = "config.toml";

impl DaemonConfig {
    /// Loads the config file - `Some(path)` from `--config`, else the
    /// default `config.toml` in the app's config dir. A missing file
    /// yields the empty config (all defaults); a present but broken
    /// file errors, it should never silently apply half defaults.
    pub(crate) fn load(path: Option<&Path>) -> Result<Self> {
        let path = match path {
            Some(path) => path.to_path_buf(),
            None => match AppDirs::new("tangible-objects").config_dir() {
                Some(dir) => dir.join(CONFIG_FILE_NAME),
                None => return Ok(Self::default()),
            },
        };
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path).into_diagnostic()?;
        let config: Self = toml::from_str(&text)
            .map_err(|error| miette::miette!("{}: {error}", path.display()))?;
        info!("config loaded: {}", path.display());
        Ok(config)
    }

    /// Merges the file values into the parsed CLI: flags keep
    /// precedence (`Option::or`), booleans OR together (a flag can
    /// only turn on), `zone` unions (CLI zones plus file zones).
    /// Enum keys are `String` in the file and parse through the same
    /// `FromStr` the flags use - misspellings report the key name.
    pub(crate) fn apply(self, cli: &mut Cli) -> Result<()> {
        cli.device = cli.device.take().or(self.device);
        cli.profiles = cli.profiles.take().or(self.profiles);
        cli.device_profiles = cli.device_profiles.take().or(self.device_profiles);
        cli.fields = cli.fields.take().or(self.fields);
        cli.tolerance = cli.tolerance.or(self.tolerance);
        cli.graphql_listen = cli.graphql_listen.or(self.graphql_listen);
        cli.mcp_listen = cli.mcp_listen.or(self.mcp_listen);
        cli.dbus |= self.dbus;
        if cli.legacy.is_none()
            && let Some(value) = self.legacy
        {
            cli.legacy = Some(parse_flag::<LegacyMode>("legacy", &value)?);
        }
        cli.stability_frames = cli.stability_frames.or(self.stability_frames);
        cli.edge_filter_mm = cli.edge_filter_mm.or(self.edge_filter_mm);
        cli.signature_hysteresis_mm = cli.signature_hysteresis_mm.or(self.signature_hysteresis_mm);
        cli.zone.extend(self.zone);
        if cli.filter_mode.is_none()
            && let Some(value) = self.filter_mode
        {
            cli.filter_mode = Some(parse_flag::<FilterMode>("filter-mode", &value)?);
        }
        if cli.completion_mode.is_none()
            && let Some(value) = self.completion_mode
        {
            cli.completion_mode = Some(parse_flag::<CompletionMode>("completion-mode", &value)?);
        }
        cli.completion_radius = cli.completion_radius.or(self.completion_radius);
        cli.completion_max_missing = cli.completion_max_missing.or(self.completion_max_missing);
        cli.completion_no_persist |= self.completion_no_persist;
        cli.affinity_factor = cli.affinity_factor.or(self.affinity_factor);
        cli.smoothing_alpha = cli.smoothing_alpha.or(self.smoothing_alpha);
        cli.no_import_slots |= self.no_import_slots;
        if cli.display_rotation.is_none()
            && let Some(value) = self.display_rotation
        {
            cli.display_rotation = Some(parse_flag::<DisplayRotation>("display-rotation", &value)?);
        }
        cli.background_alpha = cli.background_alpha.or(self.background_alpha);
        cli.dead_zones_visible |= self.dead_zones_visible;
        cli.spells_visible |= self.spells_visible;
        cli.edge_margin_visible |= self.edge_margin_visible;
        cli.fields_visible |= self.fields_visible;
        cli.ruler_visible |= self.ruler_visible;
        cli.grid_visible |= self.grid_visible;
        cli.positions_visible |= self.positions_visible;
        cli.seats_visible |= self.seats_visible;
        cli.touch_passthrough |= self.touch_passthrough;
        #[cfg(feature = "gui")]
        {
            cli.headless |= self.headless;
        }
        Ok(())
    }
}

/// Parses an enum config value through the flag's `FromStr` -
/// `key` names the TOML key for the error message.
fn parse_flag<T>(key: &str, value: &str) -> Result<T>
where
    T: std::str::FromStr,
{
    value
        .parse::<T>()
        .map_err(|_| miette::miette!("config.toml: invalid {key} \"{value}\""))
}
