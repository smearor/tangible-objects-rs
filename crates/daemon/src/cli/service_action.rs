use clap::Subcommand;

/// Lifecycle actions for the `tangible-objectsd` systemd user service.
#[derive(Subcommand)]
pub enum ServiceAction {
    /// Write the unit file under `systemd/user/` and enable it - the
    /// unit runs `--filter --gui --headless` with the auto-detected
    /// touchscreen.
    Install {
        /// Start the service right after enabling.
        #[arg(long)]
        now: bool,
    },
    /// Disable and remove the unit file.
    Uninstall,
}
