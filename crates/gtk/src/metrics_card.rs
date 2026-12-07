//! The metrics card - accumulated session counters (`SessionMetrics`)
//! and a live frame rate as a movable card on the `FloatingBoard`
//! (GUI.md §3's "Diagnostics" card). Live values draw as
//! `smearor-commons-drawing` indicators on `CairoTarget` - an fps
//! sparkline, share meters and a slot-churn strip - alongside the
//! plain text counters.

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use gtk4::Align;
use gtk4::Box as GtkBox;
use gtk4::DrawingArea;
use gtk4::Grid;
use gtk4::Label;
use gtk4::Orientation;
use gtk4::glib::ControlFlow;
use gtk4::prelude::*;
use i18n_embed_fl::fl;
use smearor_commons_color::Color;
use smearor_commons_drawing::CairoTarget;
use smearor_commons_drawing::DrawIndicatorOps;
use smearor_commons_drawing::Meter;
use smearor_commons_drawing::Orientation as MeterOrientation;
use smearor_commons_drawing::Sparkline;
use smearor_commons_drawing::StatusDot;
use smearor_commons_geometry::Circle;
use smearor_commons_geometry::Fraction;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::Rect;
use smearor_commons_geometry::Size;
use smearor_commons_geometry::Vec2;
use tangible_objects_model::SessionMetrics;

use crate::language_loader;
use crate::scene_palette::SceneColor;
use crate::shared_state::SharedState;

/// fps samples kept for the sparkline - ~12 s at the 100 ms tick.
const FPS_HISTORY: usize = 120;
/// Sparkline strip extent (px).
const SPARKLINE_WIDTH: i32 = 180;
const SPARKLINE_HEIGHT: i32 = 36;
/// Sparkline range floor - a steady low-fps line stays in the lower
/// half instead of auto-scaling to the top.
const SPARKLINE_MIN_TOP: f64 = 60.0;
/// Cells per share meter - each stands for 5% of the frame share.
const METER_SEGMENTS: usize = 20;
/// Meter strip extent (px).
const METER_WIDTH: i32 = 120;
const METER_HEIGHT: i32 = 14;
/// Churn dot radius and center-to-center pitch (px).
const CHURN_DOT_RADIUS: f64 = 4.0;
const CHURN_DOT_PITCH: f64 = 14.0;
/// Churn strip height (px).
const CHURN_STRIP_HEIGHT: i32 = 18;

/// Builds the metrics-card content: a `label | value` grid refreshed
/// from `SharedState` every 100 ms. The fps row shows the engine's
/// own publish rates - instantaneous window plus session average -
/// metered by `EngineRuntime`'s `FrameMeter`, with a `Sparkline`
/// strip over the last `FPS_HISTORY` samples underneath. The frame
/// shares (`tracked`, `generic`) draw as `Meter` cells next to their
/// `count (xx%)` text; `slot_churn` renders one `StatusDot` per
/// occupied touch slot (green = stable, amber = re-identified, red =
/// flapping).
pub fn create_metrics_card(state: &Arc<Mutex<SharedState>>) -> GtkBox {
    let grid = Grid::new();
    grid.set_column_spacing(12);
    grid.set_row_spacing(4);

    let frames_value = add_row(&grid, 0, &fl!(language_loader(), "metric-frames"));
    let fps_value = add_row(&grid, 1, &fl!(language_loader(), "metric-fps"));
    let fps_history: Rc<RefCell<VecDeque<f64>>> =
        Rc::new(RefCell::new(VecDeque::with_capacity(FPS_HISTORY)));
    let sparkline = sparkline_area(fps_history.clone());
    grid.attach(&sparkline, 0, 2, 2, 1);
    let contacts_value = add_row(&grid, 3, &fl!(language_loader(), "metric-contacts"));
    let tracked_meter = meter_area(state.clone(), |s| {
        (
            ratio(s.metrics.tracked_frames.as_u64(), s.metrics.frames.as_u64()),
            SceneColor::TouchStable.color(),
        )
    });
    let tracked_value = add_meter_row(
        &grid,
        4,
        &fl!(language_loader(), "metric-tracked"),
        &tracked_meter,
    );
    let active_value = add_row(&grid, 5, &fl!(language_loader(), "metric-active"));
    let generic_meter = meter_area(state.clone(), |s| {
        (
            ratio(s.metrics.generic_frames.as_u64(), s.metrics.frames.as_u64()),
            SceneColor::Field.color(),
        )
    });
    let generic_value = add_meter_row(
        &grid,
        6,
        &fl!(language_loader(), "metric-generic"),
        &generic_meter,
    );
    let candidates_value = add_row(&grid, 7, &fl!(language_loader(), "metric-candidates"));
    let tangibles_value = add_row(&grid, 8, &fl!(language_loader(), "metric-tangibles"));
    add_name(&grid, 9, &fl!(language_loader(), "metric-slot-churn"));
    let churn_strip = churn_area(state);
    grid.attach(&churn_strip, 1, 9, 1, 1);

    let state_tick = state.clone();
    let last_signature = Rc::new(Cell::new(0u64));
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        let s = match state_tick.lock() {
            Ok(s) => s,
            Err(_) => return ControlFlow::Continue,
        };
        // Everything on this card derives from `metrics` (or the
        // fps history fed from it) - a stable hot signature means
        // no new frame arrived and every label/meter is already
        // current, so skip the writes and repaints entirely.
        let signature = s.hot_signature();
        if signature == last_signature.get() {
            return ControlFlow::Continue;
        }
        last_signature.set(signature);
        let metrics = &s.metrics;
        let frames = metrics.frames.as_u64();
        frames_value.set_label(&frames.to_string());
        fps_value.set_label(&match (metrics.fps, metrics.avg_fps) {
            (Some(rate), Some(average)) => {
                format!("{:.1} (Ø {:.1})", rate.as_f64(), average.as_f64())
            }
            (Some(rate), None) => format!("{:.1}", rate.as_f64()),
            _ => "–".to_string(),
        });
        if let Some(rate) = metrics.fps {
            let mut history = fps_history.borrow_mut();
            if history.len() == FPS_HISTORY {
                history.pop_front();
            }
            history.push_back(rate.as_f64());
        }
        sparkline.queue_draw();
        contacts_value.set_label(&metrics.contacts.as_u32().to_string());
        tracked_value.set_label(&format!(
            "{} ({:.0}%)",
            metrics.tracked_frames.as_u64(),
            percent(metrics.tracked_frames.as_u64(), frames)
        ));
        tracked_meter.queue_draw();
        active_value.set_label(&format!(
            "{} ({:.0}%)",
            metrics.active_frames.as_u64(),
            percent(metrics.active_frames.as_u64(), frames)
        ));
        generic_value.set_label(&format!(
            "{} ({:.0}%)",
            metrics.generic_frames.as_u64(),
            percent(metrics.generic_frames.as_u64(), frames)
        ));
        generic_meter.queue_draw();
        candidates_value.set_label(&metrics.candidates_tested.as_u64().to_string());
        tangibles_value.set_label(&metrics.tangible_count.as_u64().to_string());
        let slots = churn_slots(metrics);
        churn_strip.set_content_width((slots.len() as f64 * CHURN_DOT_PITCH).ceil() as i32);
        churn_strip.set_tooltip_text(Some(
            &slots
                .iter()
                .map(|(slot, ids)| format!("{slot}: {ids}"))
                .collect::<Vec<_>>()
                .join(" · "),
        ));
        churn_strip.queue_draw();
        ControlFlow::Continue
    });

    let body = GtkBox::new(Orientation::Vertical, 0);
    body.append(&grid);
    body
}

/// `part` as a percentage of `total`, `0` for an empty session.
fn percent(part: u64, total: u64) -> f64 {
    ratio(part, total) * 100.0
}

/// `part` as a `0.0..=1.0` share of `total`, `0` for an empty session.
fn ratio(part: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        part as f64 / total as f64
    }
}

/// Appends the dimmed name cell of `row` to `grid`.
fn add_name(grid: &Grid, row: i32, name: &str) {
    let name_label = Label::new(Some(name));
    name_label.set_halign(Align::Start);
    name_label.set_opacity(0.6);
    grid.attach(&name_label, 0, row, 1, 1);
}

/// Appends a `label | value` row to `grid` at `row`; returns the
/// value label so the refresh tick can rewrite it.
fn add_row(grid: &Grid, row: i32, name: &str) -> Label {
    add_name(grid, row, name);
    let value = Label::new(Some("–"));
    value.set_halign(Align::End);
    grid.attach(&value, 1, row, 1, 1);
    value
}

/// Appends a `label | meter + value` row: the meter visualizes the
/// share, the label keeps the absolute count and percentage.
fn add_meter_row(grid: &Grid, row: i32, name: &str, meter: &DrawingArea) -> Label {
    add_name(grid, row, name);
    let cell = GtkBox::new(Orientation::Horizontal, 8);
    meter.set_valign(Align::Center);
    cell.append(meter);
    let value = Label::new(Some("–"));
    value.set_halign(Align::End);
    value.set_hexpand(true);
    cell.append(&value);
    grid.attach(&cell, 1, row, 1, 1);
    value
}

/// The fps trend strip: a `Sparkline` over `history` with a filled
/// baseline, range-pinned to `0..top` so a flat series does not
/// rescale away. `history` is fed by the refresh tick.
fn sparkline_area(history: Rc<RefCell<VecDeque<f64>>>) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_width(SPARKLINE_WIDTH);
    area.set_content_height(SPARKLINE_HEIGHT);
    area.set_draw_func(move |_area, cr, width, height| {
        let samples: Vec<f64> = history.borrow().iter().copied().collect();
        let color = SceneColor::Field.color();
        let top = samples
            .iter()
            .fold(SPARKLINE_MIN_TOP, |top, sample| top.max(*sample));
        let mut target = CairoTarget::new(cr, Size::new(width.max(0) as u32, height.max(0) as u32));
        let _ = target.draw_sparkline(
            Sparkline::new(
                Rect::new(
                    Vec2::<Pixels>::ZERO,
                    Vec2::<Pixels>::new(f64::from(width), f64::from(height)),
                ),
                &samples,
                color,
                Pixels::new(1.5),
            )
            .with_range(0.0, top)
            .with_fill(color.with_alpha(0.2)),
        );
    });
    area
}

/// A `Meter` strip fed from `SharedState` on every redraw - `read`
/// projects the state onto the `(share, color)` the `METER_SEGMENTS`
/// cells display; the track is the same color faded. Shared with the
/// profiles card's per-pattern match-quality meters.
pub(crate) fn meter_area(
    state: Arc<Mutex<SharedState>>,
    read: impl Fn(&SharedState) -> (f64, Color<f64>) + 'static,
) -> DrawingArea {
    meter_area_sized(state, read, METER_WIDTH, METER_HEIGHT)
}

/// [`meter_area`] with an explicit strip extent - roster cards run
/// narrower meters than the metrics card's headline strips.
pub(crate) fn meter_area_sized(
    state: Arc<Mutex<SharedState>>,
    read: impl Fn(&SharedState) -> (f64, Color<f64>) + 'static,
    width: i32,
    height: i32,
) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_width(width);
    area.set_content_height(height);
    area.set_draw_func(move |_area, cr, width, height| {
        let Ok(s) = state.lock() else {
            return;
        };
        let (value, color) = read(&s);
        let mut target = CairoTarget::new(cr, Size::new(width.max(0) as u32, height.max(0) as u32));
        let _ = target.draw_meter(Meter::new(
            Rect::new(
                Vec2::<Pixels>::ZERO,
                Vec2::<Pixels>::new(f64::from(width), f64::from(height)),
            ),
            MeterOrientation::Horizontal,
            METER_SEGMENTS,
            Pixels::new(2.0),
            Fraction::new(value),
            color,
            color.with_alpha(0.25),
        ));
    });
    area
}

/// The slot-churn strip: one `StatusDot` per occupied touch slot,
/// `churn_color`-coded by the distinct tracking IDs the slot saw.
/// The tick sizes the strip to the slot count and sets the per-slot
/// counts as tooltip.
fn churn_area(state: &Arc<Mutex<SharedState>>) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_height(CHURN_STRIP_HEIGHT);
    let state_draw = state.clone();
    area.set_draw_func(move |_area, cr, width, height| {
        let Ok(s) = state_draw.lock() else {
            return;
        };
        let slots = churn_slots(&s.metrics);
        let mut target = CairoTarget::new(cr, Size::new(width.max(0) as u32, height.max(0) as u32));
        let center_y = f64::from(height) / 2.0;
        for (index, (_slot, ids)) in slots.iter().enumerate() {
            let color = churn_color(*ids);
            let center_x = CHURN_DOT_PITCH / 2.0 + index as f64 * CHURN_DOT_PITCH;
            let _ = target.draw_status_dot(
                StatusDot::new(
                    Circle::new(Vec2::<Pixels>::new(center_x, center_y), CHURN_DOT_RADIUS),
                    color,
                )
                .with_halo(color.with_alpha(0.3)),
            );
        }
    });
    area
}

/// The slot-churn table sorted by slot index - `(slot, distinct
/// tracking IDs)` pairs for both the strip and its tooltip.
fn churn_slots(metrics: &SessionMetrics) -> Vec<(u32, u32)> {
    let mut slots: Vec<(u32, u32)> = metrics
        .slot_churn
        .iter()
        .map(|(slot, ids)| (slot.as_u32(), ids.as_u32()))
        .collect();
    slots.sort_unstable();
    slots
}

/// The churn level color: 1 ID is a perfectly stable contact
/// (green), 2-3 occasional re-identification (amber), beyond that
/// flapping (red).
fn churn_color(ids: u32) -> Color<f64> {
    if ids <= 1 {
        SceneColor::TouchStable.color()
    } else if ids <= 3 {
        SceneColor::Seat.color()
    } else {
        SceneColor::Error.color()
    }
}
