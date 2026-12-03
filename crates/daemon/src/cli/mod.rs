//! Command-line subcommands of `tangible-objects` - the `service`
//! lifecycle actions (they do not start the daemon).

mod commands;
mod service_action;

pub use commands::Commands;
pub use service_action::ServiceAction;
