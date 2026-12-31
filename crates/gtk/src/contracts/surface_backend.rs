//! `TangibleSurfaceBackend` - `io.smearor.Surface1` over the daemon's
//! [`SharedState`] (no [`SmearorTranslucency`] wrap: the surface state
//! lives in the runtime mirror, not in a widget).
//!
//! Property map: `ClickThrough` is `state.touch_passthrough` (the
//! input-region sync in `crate::passthrough`), `ClickThroughRegion`
//! reports the region the passthrough tick last uploaded to the
//! surface, `BackgroundOpacity` is `state.background_alpha` (the
//! `.surface-bg` CSS layer), `Hidden` is `!state.visible` - the
//! `SetGuiVisible` funnel every interface writes through.
//!
//! Writes go through [`send_command`]: a contract pick is
//! indistinguishable from a `SetTouchPassthrough`/`SetBackgroundAlpha`/
//! `SetGuiVisible` `ControlCommand` issued by D-Bus, GraphQL or MCP -
//! the runtime stays authoritative and mirrors back into `state` on
//! the next sync, so cross-interface state never drifts.
//!
//! None of the mirrored fields has a change signal: [`Self::poll`]
//! diffs them once per GUI tick and fires the armed `watch` callback -
//! it catches contract writes, interface commands and in-app toggles
//! alike. Echoed writes leave the mirrored values untouched, so
//! nothing fires and the report/forward loop stays closed.

use crate::passthrough::region_hash;
use crate::shared_state::SharedState;
use crate::shared_state::send_command;
use gtk4::cairo::Region;
use smearor_commons_color::Alpha;
use smearor_commons_color::AlphaPercent;
use smearor_commons_geometry::Rectangle;
use smearor_translucency::property_name;
use smearor_translucency::translucency::surface_backend::SurfaceBackend;
use smearor_translucency::translucency::surface_backend::WatchCallback;
use smearor_translucency_model::SurfaceCapabilities;
use smearor_translucency_model::SurfaceRegion;
use std::cell::Cell;
use std::cell::RefCell;
use std::fmt::Debug;
use std::fmt::Formatter;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use tangible_objects_runtime::ControlCommand;

/// `io.smearor.Surface1` on the daemon's [`SharedState`].
///
/// `caps = CLICK_THROUGH | CLICK_THROUGH_REGION | BACKGROUND_OPACITY |
/// HIDDEN`. The child/color/animation properties have no daemon
/// counterpart (cards own their own chrome alpha; transitions are not
/// animated).
pub struct TangibleSurfaceBackend {
    /// The device-thread-written mirror every surface read consults.
    state: Arc<Mutex<SharedState>>,
    /// The region the passthrough tick last uploaded to the surface -
    /// shared with `crate::passthrough::wire_passthrough`.
    last_applied: Rc<RefCell<Option<(Region, gtk4::gdk::Surface)>>>,
    /// The armed `watch` callback - `None` until the service arms it.
    watch: Rc<RefCell<Option<WatchCallback>>>,
    /// The `touch_passthrough` the last `poll` saw.
    last_click_through: Cell<bool>,
    /// The `background_alpha` the last `poll` saw.
    last_background_opacity: Cell<Alpha>,
    /// The `!visible` the last `poll` saw.
    last_hidden: Cell<bool>,
    /// The applied-region content hash the last `poll` saw.
    last_region_hash: Cell<u64>,
}

impl Debug for TangibleSurfaceBackend {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TangibleSurfaceBackend").finish()
    }
}

impl TangibleSurfaceBackend {
    /// A backend bound to the shared state; `last_applied` is the
    /// passthrough machinery's uploaded-region cell.
    pub fn new(
        state: Arc<Mutex<SharedState>>,
        last_applied: Rc<RefCell<Option<(Region, gtk4::gdk::Surface)>>>,
    ) -> Self {
        // The diffs seed from the live mirror - an unusual launch
        // value (`--background-alpha`, a restored pick) is not a
        // change worth a `PropertiesChanged`.
        let (click_through, opacity, hidden) = state
            .lock()
            .map(|s| {
                (
                    s.touch_passthrough,
                    Alpha::new(s.background_alpha.as_f64()),
                    !s.visible,
                )
            })
            .unwrap_or_default();
        let last_region_hash = Cell::new(
            last_applied
                .borrow()
                .as_ref()
                .map(|(region, _)| region_hash(region))
                .unwrap_or(0),
        );
        Self {
            state,
            last_applied,
            watch: Rc::new(RefCell::new(None)),
            last_click_through: Cell::new(click_through),
            last_background_opacity: Cell::new(opacity),
            last_hidden: Cell::new(hidden),
            last_region_hash,
        }
    }
}

impl SurfaceBackend for TangibleSurfaceBackend {
    /// The `.surface-bg` alpha the runtime mirror reports - the same
    /// value GraphQL's `backgroundAlpha` serves.
    fn background_opacity(&self) -> Alpha {
        self.state
            .lock()
            .map(|s| Alpha::new(s.background_alpha.as_f64()))
            .unwrap_or(Alpha::OPAQUE)
    }

    /// An `n`-command pick by another name: `SetBackgroundAlpha` goes
    /// through the control-command channel, so the runtime state (and
    /// every interface snapshot built from it) follows the write.
    /// `AlphaPercent` granularity matches the daemon's own percent
    /// semantics.
    fn set_background_opacity(&self, opacity: Alpha) {
        send_command(
            &self.state,
            ControlCommand::SetBackgroundAlpha(AlphaPercent::new(opacity.percent())),
        );
    }

    /// `touch_passthrough` mirrored from the runtime - the flag the
    /// input-region tick reads.
    fn click_through(&self) -> bool {
        self.state
            .lock()
            .map(|s| s.touch_passthrough)
            .unwrap_or(false)
    }

    /// `SetTouchPassthrough` through the command channel - the same
    /// pick the filter card's toggle and the `tp` interface commands
    /// make.
    fn set_click_through(&self, click_through: bool) {
        send_command(
            &self.state,
            ControlCommand::SetTouchPassthrough(click_through),
        );
    }

    /// The live input region the passthrough tick last uploaded -
    /// decomposed to the contract's `a(iiii)` rect list. Empty while
    /// passthrough is off or no surface took an upload yet.
    fn click_through_region(&self) -> SurfaceRegion {
        let applied = self.last_applied.borrow();
        let Some((region, _)) = applied.as_ref() else {
            return SurfaceRegion::default();
        };
        SurfaceRegion::new(
            (0..region.num_rectangles())
                .map(|index| Rectangle::from(region.rectangle(index)))
                .collect(),
        )
    }

    /// `Hidden` reads `!state.visible` - the mirrored `gui_visible`
    /// the interfaces also serve, so a `SetGuiVisible` from D-Bus and
    /// a `SetHidden` from pm report identically.
    fn hidden(&self) -> bool {
        self.state.lock().map(|s| !s.visible).unwrap_or(false)
    }

    /// `SetGuiVisible(!hidden)` through the command channel - the
    /// daemon's own visibility funnel maps/unmaps the toplevel on the
    /// next GUI tick; engine state and all interfaces keep serving.
    fn set_hidden(&self, hidden: bool) {
        send_command(&self.state, ControlCommand::SetGuiVisible(!hidden));
    }

    /// Region application is owned by the passthrough machinery, not
    /// the widget built-in this backend never runs under.
    fn apply_input_region(&self, click_through: bool) -> bool {
        let _ = click_through;
        true
    }

    fn capabilities(&self) -> SurfaceCapabilities {
        SurfaceCapabilities::CLICK_THROUGH
            | SurfaceCapabilities::CLICK_THROUGH_REGION
            | SurfaceCapabilities::BACKGROUND_OPACITY
            | SurfaceCapabilities::HIDDEN
    }

    /// The mirror fields fire no signal - `poll` does the diffing;
    /// the returned closure disarms the callback.
    fn watch(&self, callback: WatchCallback) -> Option<Box<dyn FnOnce()>> {
        let cell = self.watch.clone();
        *cell.borrow_mut() = Some(callback);
        Some(Box::new(move || *cell.borrow_mut() = None))
    }

    /// Diffs the mirrored values once per GUI tick and fires the
    /// armed callback per moved property - `ClickThroughRegion` diffs
    /// on the uploaded region's content hash.
    fn poll(&self) {
        let watch = self.watch.borrow();
        let Some(callback) = watch.as_ref() else {
            return;
        };
        let (click_through, opacity, hidden) = self
            .state
            .lock()
            .map(|s| {
                (
                    s.touch_passthrough,
                    Alpha::new(s.background_alpha.as_f64()),
                    !s.visible,
                )
            })
            .unwrap_or_default();
        if click_through != self.last_click_through.replace(click_through) {
            callback(property_name::CLICK_THROUGH);
        }
        if opacity != self.last_background_opacity.replace(opacity) {
            callback(property_name::BACKGROUND_OPACITY);
        }
        if hidden != self.last_hidden.replace(hidden) {
            callback(property_name::HIDDEN);
        }
        let region_hash = self
            .last_applied
            .borrow()
            .as_ref()
            .map(|(region, _)| region_hash(region))
            .unwrap_or(0);
        if region_hash != self.last_region_hash.replace(region_hash) {
            callback(property_name::CLICK_THROUGH_REGION);
        }
    }
}
