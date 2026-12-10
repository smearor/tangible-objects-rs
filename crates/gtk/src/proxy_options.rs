use tangible_objects_engine::LegacyMode;
use tangible_objects_model::FrameCount;

/// Optional filter-proxy setup for [`crate::run_gui`]'s device loop -
/// carried on [`crate::GuiOptions::proxy`].
///
/// `Some` puts the loop into `--filter` semantics on top of the
/// visualization: the source device is grabbed (`EVIOCGRAB`), mirrored
/// onto a uinput clone and tangible contacts are suppressed there -
/// detection and rendering still see the full raw stream while the
/// compositor (and the GUI's own cards) receive only what the proxy
/// forwards (FILTER_PROXY_VIRTUAL.md).
#[derive(Debug, Clone, Copy)]
pub struct ProxyOptions {
    /// Consecutive match frames before a matched slot is suppressed
    /// (`--stability-frames`); `None` keeps the stage default.
    pub stability: Option<FrameCount>,
    /// BTN_TOUCH/ABS_X/Y emission policy on the clone (`--legacy`).
    pub legacy: Option<LegacyMode>,
}
