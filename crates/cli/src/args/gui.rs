//! `gui` args - daemon-embedded GUI window control.

/// `gui` args.
#[derive(Debug, clap::Args)]
pub struct GuiArgs {
    /// The GUI action to run.
    #[command(subcommand)]
    pub command: GuiCommand,
}

/// `gui` subcommands.
#[derive(Debug, clap::Subcommand)]
pub enum GuiCommand {
    /// Show the daemon's GUI window (`setGuiVisible`).
    Show,
    /// Hide the daemon's GUI window - the daemon keeps running
    /// (`setGuiVisible`).
    Hide,
}
