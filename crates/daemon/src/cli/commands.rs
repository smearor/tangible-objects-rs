use crate::cli::ServiceAction;
use clap::Subcommand;

/// Top-level subcommands of `tangible-objects` - service lifecycle
/// actions that run instead of a detection mode, never alongside one.
#[derive(Subcommand)]
pub enum Commands {
    /// Manage the `tangible-objectsd` systemd user service.
    Service {
        /// The service action to perform.
        #[command(subcommand)]
        action: ServiceAction,
    },
}
