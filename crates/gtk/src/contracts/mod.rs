//! D-Bus contract registration: exposes the daemon's surface state
//! as an `io.smearor.*` service so a process manager can read and
//! write the overlay from outside. `install` is a no-op without a
//! session-bus connection (windowed run under a plain
//! `GApplication`).
//!
//! Only `Surface1` is armed - the daemon serves `ClickThrough`,
//! `ClickThroughRegion`, `BackgroundOpacity` and `Hidden` honestly;
//! `Rotation1`, `Style1` and `Presentation1` have no faithful
//! counterpart in the daemon's state.
//!
//! The mirrored fields have no change signal - the GUI tick calls
//! [`ContractServices::poll`] once per frame; the backend diffs and
//! fires the armed watch callback on a moved value. Contract writes,
//! interface commands and in-app toggles all surface through the same
//! diff.

mod surface_backend;

use crate::shared_state::SharedState;
use gtk4::cairo::Region;
use gtk4::gio::DBusConnection;
use smearor_shell::ContractHost;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use surface_backend::TangibleSurfaceBackend;

pub use smearor_shell::ContractServices;

/// Arms `io.smearor.Surface1` on the [`ContractHost`] - it applies
/// the `IO_SMEAROR_SURFACE_*` environment overrides before
/// registering (the pm injects them at spawn so a desired contract
/// state, and writes made while the daemon was down, carries into
/// this incarnation). `None` registers nothing.
///
/// `last_applied` is the region cell the passthrough machinery
/// uploads into - shared so `ClickThroughRegion` reports the live
/// region, not a snapshot.
pub fn install(
    connection: Option<&DBusConnection>,
    state: Arc<Mutex<SharedState>>,
    last_applied: Rc<RefCell<Option<(Region, gtk4::gdk::Surface)>>>,
) -> ContractServices {
    ContractHost::new()
        .with_surface(TangibleSurfaceBackend::new(state, last_applied))
        .install(connection)
}
