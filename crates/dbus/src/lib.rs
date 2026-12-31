//! D-Bus interface for the tangible detection engine.
//!
//! Exposes the [`EngineRuntime`](tangible_objects_runtime::EngineRuntime)
//! state on the session bus: `io.smearor.tangible-objects.Engine`
//! serves `io.smearor.TangibleObjects1` at
//! `/io/smearor/TangibleObjects` with methods for queries/control and
//! signals for domain events.
//!
//! [`serve`] runs the service; [`spawn`] runs it on a dedicated thread with
//! its own tokio runtime so the synchronous device loop stays untouched.

mod serve;
mod service;

pub use serve::BUS_NAME;
pub use serve::OBJECT_PATH;
pub use serve::serve;
pub use serve::spawn;
pub use service::EngineService;
pub use service::OwnerSessions;
