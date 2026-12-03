use std::sync::Arc;
use std::sync::RwLock;

use smearor_commons_daemon::RuntimeHandle;
use tokio::sync::broadcast;
use tokio::sync::mpsc::error::SendError;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::watch;

use tangible_objects_model::SeatSession;
use tangible_objects_model::SeatTracker;
use tangible_objects_model::TangibleSet;

use super::ControlCommand;
use super::DomainEvent;
use super::EngineSnapshot;
use super::ProfileInfo;

/// Cloneable consumer-side handle for interface crates.
///
/// Provides event subscription, snapshot access and the control channel -
/// everything an interface needs without engine access.
#[derive(Clone)]
pub struct EngineHandle {
    /// Channel ends shared with the runtime - cloneable without a
    /// `Clone` bound on `ControlCommand` (its oneshot replies cannot
    /// be `Clone`) thanks to the handle's manual `Clone` impl.
    inner: RuntimeHandle<DomainEvent, EngineSnapshot, ControlCommand>,
    /// Static Tangible Object Set definitions loaded at session start.
    sets: Arc<Vec<TangibleSet>>,
    /// Profile list shared with the runtime - dynamic registrations are
    /// published through it.
    profiles: Arc<RwLock<Vec<ProfileInfo>>>,
    /// Seat-session registry shared with the runtime - session
    /// claims and roster changes are visible to interface readers
    /// between frames (the `profiles` channel's seat counterpart).
    seat_tracker: Arc<RwLock<SeatTracker>>,
}

impl EngineHandle {
    /// Wraps the consumer-side handle paired by
    /// `EngineRuntime::with_capacity` with the session's shared state.
    pub(super) fn new(
        inner: RuntimeHandle<DomainEvent, EngineSnapshot, ControlCommand>,
        sets: Arc<Vec<TangibleSet>>,
        profiles: Arc<RwLock<Vec<ProfileInfo>>>,
        seat_tracker: Arc<RwLock<SeatTracker>>,
    ) -> Self {
        Self {
            inner,
            sets,
            profiles,
            seat_tracker,
        }
    }

    /// Subscribes to the domain event stream.
    ///
    /// Each call returns an independent receiver; lagging receivers drop
    /// the oldest events.
    pub fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
        self.inner.subscribe()
    }

    /// The latest published snapshot.
    pub fn snapshot(&self) -> EngineSnapshot {
        self.inner.snapshot()
    }

    /// Watches the snapshot for change notifications.
    pub fn watch_snapshot(&self) -> watch::Receiver<EngineSnapshot> {
        self.inner.watch_snapshot()
    }

    /// The configured Tangible Object Set definitions.
    pub fn sets(&self) -> &[TangibleSet] {
        &self.sets
    }

    /// The claimed seat sessions with their rosters - reads the live
    /// registry so claim/roster changes are visible between frames
    /// (TANGIBLE_OBJECTS_TABLE_TOP_SEAT.md).
    pub fn seat_sessions(&self) -> Vec<SeatSession> {
        self.seat_tracker
            .read()
            .map(|tracker| tracker.sessions().to_vec())
            .unwrap_or_default()
    }

    /// Info of the loaded plus dynamically registered figure profiles.
    pub fn profiles(&self) -> Vec<ProfileInfo> {
        self.profiles
            .read()
            .map(|profiles| profiles.clone())
            .unwrap_or_default()
    }

    /// Sends a control command to the daemon's device loop.
    pub async fn send_command(
        &self,
        command: ControlCommand,
    ) -> Result<(), Box<SendError<ControlCommand>>> {
        self.inner.send_command(command).await
    }

    /// Non-blocking variant of [`Self::send_command`].
    pub fn try_send_command(
        &self,
        command: ControlCommand,
    ) -> Result<(), Box<TrySendError<ControlCommand>>> {
        self.inner.try_send_command(command)
    }
}
