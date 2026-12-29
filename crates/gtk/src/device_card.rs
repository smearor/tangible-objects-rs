//! The device card - input-device identity, calibration provenance
//! and a to-scale sketch of the touch surface as a movable card on
//! the `FloatingBoard` (concepts/planned/GUI.md §3). Carries the
//! former calibration card's `Quelle` row plus ruler/grid toggles.

use std::f64::consts::FRAC_PI_2;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use gtk4::Align;
use gtk4::Box as GtkBox;
use gtk4::DrawingArea;
use gtk4::Grid;
use gtk4::Label;
use gtk4::Orientation;
use gtk4::Separator;
use gtk4::ToggleButton;
use gtk4::glib::ControlFlow;
use gtk4::prelude::*;
use i18n_embed_fl::fl;
use tangible_objects_model::DeviceInfo;
use tangible_objects_model::DisplayRotation;
use tangible_objects_runtime::ControlCommand;

use crate::calibration_source::CalibrationSource;
use crate::language_loader;
use crate::shared_state::SharedState;
use crate::shared_state::send_command;

/// Margin budget around the surface sketch: the width dimension sits
/// above the rect, the rotated height dimension at its right edge and
/// the resolution below it.
const SKETCH_MARGIN_TOP: f64 = 24.0;
const SKETCH_MARGIN_RIGHT: f64 = 32.0;
const SKETCH_MARGIN_BOTTOM: f64 = 20.0;
const SKETCH_MARGIN_LEFT: f64 = 10.0;

/// Data rows in the info table (`label | value` pairs).
const TABLE_ROWS: i32 = 8;

/// `SharedState` flag reader - the overlay toggles sync their
/// checked state from it.
type OverlayRead = fn(&SharedState) -> bool;

/// Builds the device-card content: ruler/grid toggles on top, the
/// to-scale surface sketch, then a `label | value` grid - refreshed
/// from `SharedState` every 100 ms. The calibration provenance
/// (`s.calibration_source`) lands once the evdev loop applied the
/// effective calibration; `device_error` covers the open-failure
/// path (the same string the canvas would show).
pub fn create_device_card(state: &Arc<Mutex<SharedState>>, device_path: &str) -> GtkBox {
    // Ruler/grid quick toggles - the same `Set*Visible` commands the
    // visualization card sends, synced back in the tick below so
    // interface mutations flip the buttons too.
    let toggles = GtkBox::new(Orientation::Horizontal, 0);
    toggles.add_css_class("linked");
    toggles.set_halign(Align::Center);
    let mut overlay_buttons: Vec<(ToggleButton, OverlayRead)> = Vec::new();
    let mut add_overlay_toggle =
        |label: &str, read: OverlayRead, command: fn(bool) -> ControlCommand| {
            let btn = ToggleButton::with_label(label);
            btn.set_active(state.lock().map(|s| read(&s)).unwrap_or_default());
            let state_click = state.clone();
            btn.connect_toggled(move |b| {
                send_command(&state_click, command(b.is_active()));
            });
            toggles.append(&btn);
            overlay_buttons.push((btn, read));
        };
    add_overlay_toggle(
        &fl!(language_loader(), "toggle-ruler"),
        |s| s.ruler_visible,
        ControlCommand::SetRulerVisible,
    );
    add_overlay_toggle(
        &fl!(language_loader(), "toggle-grid"),
        |s| s.grid_visible,
        ControlCommand::SetGridVisible,
    );

    // The to-scale surface sketch - redrawn only when calibration or
    // device name actually change.
    let visual = DrawingArea::new();
    visual.set_content_height(160);
    visual.set_hexpand(true);
    let state_draw = state.clone();
    visual.set_draw_func(move |_, cr, width, height| {
        draw_surface_sketch(cr, f64::from(width), f64::from(height), &state_draw);
    });

    // The info table: label | value rows framed by separators - top
    // and bottom border, a line under every row, a vertical divider
    // between the columns.
    let grid = Grid::new();
    grid.set_column_spacing(10);
    grid.set_row_spacing(4);
    grid.attach(&Separator::new(Orientation::Horizontal), 0, 0, 3, 1);
    grid.attach(
        &Separator::new(Orientation::Vertical),
        1,
        0,
        1,
        TABLE_ROWS * 2 + 1,
    );

    let name_value = add_row(&grid, 0, &fl!(language_loader(), "device-name"));
    let path_value = add_row(&grid, 1, &fl!(language_loader(), "device-path"));
    let source_value = add_row(&grid, 2, &fl!(language_loader(), "cal-source"));
    let surface_value = add_row(&grid, 3, &fl!(language_loader(), "device-surface"));
    let res_value = add_row(&grid, 4, &fl!(language_loader(), "device-resolution"));
    let x_range_value = add_row(&grid, 5, &fl!(language_loader(), "device-x-range"));
    let y_range_value = add_row(&grid, 6, &fl!(language_loader(), "device-y-range"));
    let status_value = add_row(&grid, 7, &fl!(language_loader(), "device-status"));

    path_value.set_label(device_path);

    let state_tick = state.clone();
    let visual_tick = visual.clone();
    let mut applied = state_tick
        .lock()
        .map(|s| {
            overlay_buttons
                .iter()
                .map(|(_, read)| read(&s))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut last_sketch_key = None;
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        let s = match state_tick.lock() {
            Ok(s) => s,
            Err(_) => return ControlFlow::Continue,
        };
        source_value.set_label(&match s.calibration_source {
            Some(CalibrationSource::Device) => fl!(language_loader(), "cal-source-device"),
            Some(CalibrationSource::Profile) => fl!(language_loader(), "cal-source-profile"),
            None => "–".to_string(),
        });
        match &s.device_info {
            Some(info) => {
                surface_value.set_label(&match &s.calibration {
                    Some(cal) => format!(
                        "{:.0} × {:.0} mm",
                        cal.width_mm().as_f64(),
                        cal.height_mm().as_f64()
                    ),
                    None => "–".to_string(),
                });
                fill_device_rows(
                    &name_value,
                    &res_value,
                    &x_range_value,
                    &y_range_value,
                    info,
                );
            }
            None => {
                for value in [
                    &name_value,
                    &surface_value,
                    &res_value,
                    &x_range_value,
                    &y_range_value,
                ] {
                    value.set_label("–");
                }
            }
        }
        match &s.device_error {
            Some(error) => status_value.set_label(error),
            None => status_value.set_label(&fl!(language_loader(), "device-status-ok")),
        }
        // Overlay changes from interface commands land in shared
        // state via the device loop - sync the buttons (set_active
        // re-fires toggled and re-sends an idempotent command).
        for ((btn, read), applied) in overlay_buttons.iter().zip(applied.iter_mut()) {
            let current = read(&s);
            if current != *applied {
                *applied = current;
                btn.set_active(current);
            }
        }
        // Sketch inputs changed - queue one repaint.
        let sketch_key = (
            s.calibration,
            s.rotation,
            s.device_info.as_ref().and_then(|info| info.name.clone()),
        );
        if last_sketch_key.as_ref() != Some(&sketch_key) {
            last_sketch_key = Some(sketch_key);
            visual_tick.queue_draw();
        }
        ControlFlow::Continue
    });

    let body = GtkBox::new(Orientation::Vertical, 6);
    body.append(&toggles);
    body.append(&visual);
    body.append(&Separator::new(Orientation::Horizontal));
    body.append(&grid);
    body
}

/// The to-scale surface sketch: a rectangle in the calibrated aspect
/// ratio as the *displayed* surface sees it (`s.rotation` swaps the
/// axes on quarter turns), dimension annotations along the top edge
/// (width), the right edge (height, rotated) and below the rect
/// (resolution), plus the whitespace-stripped device name at the
/// center. Draws a dimmed `–` until the calibration lands.
fn draw_surface_sketch(
    cr: &gtk4::cairo::Context,
    width: f64,
    height: f64,
    state: &Arc<Mutex<SharedState>>,
) {
    let Ok(s) = state.lock() else {
        return;
    };
    let Some(cal) = s.calibration else {
        cr.set_source_rgba(0.6, 0.6, 0.6, 0.8);
        centered_text(cr, "–", width / 2.0, height / 2.0, 16.0);
        return;
    };
    // The sketch mirrors the displayed surface, not the panel's native
    // frame - a 90°/270° display rotation swaps width and height.
    let rotation = s.rotation;
    let (surface_w, surface_h) = if rotation.swaps_axes() {
        (cal.height_mm(), cal.width_mm())
    } else {
        (cal.width_mm(), cal.height_mm())
    };
    let aspect = surface_w.as_f64() / surface_h.as_f64();
    let avail_w = (width - SKETCH_MARGIN_LEFT - SKETCH_MARGIN_RIGHT).max(0.0);
    let avail_h = (height - SKETCH_MARGIN_TOP - SKETCH_MARGIN_BOTTOM).max(0.0);
    let mut rect_w = avail_w.min(avail_h * aspect);
    let mut rect_h = rect_w / aspect;
    if rect_h > avail_h {
        rect_h = avail_h;
        rect_w = rect_h * aspect;
    }
    if rect_w <= 0.0 || rect_h <= 0.0 {
        return;
    }
    let x0 = SKETCH_MARGIN_LEFT + (avail_w - rect_w) / 2.0;
    let y0 = SKETCH_MARGIN_TOP + (avail_h - rect_h) / 2.0;

    // The surface itself: translucent fill, fine outline.
    cr.rectangle(x0, y0, rect_w, rect_h);
    cr.set_source_rgba(0.92, 0.93, 0.96, 0.08);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(0.92, 0.93, 0.96, 0.55);
    cr.set_line_width(1.5);
    let _ = cr.stroke();

    // Width dimension: extension line above the rect, end ticks,
    // centered mm label.
    let dim_y = y0 - 6.0;
    cr.set_source_rgba(0.8, 0.8, 0.8, 0.6);
    cr.set_line_width(0.8);
    cr.move_to(x0, dim_y);
    cr.line_to(x0 + rect_w, dim_y);
    for x in [x0, x0 + rect_w] {
        cr.move_to(x, dim_y - 3.0);
        cr.line_to(x, dim_y + 3.0);
    }
    let _ = cr.stroke();
    cr.set_source_rgba(0.85, 0.85, 0.85, 0.9);
    centered_text(
        cr,
        &format!("{:.0} mm", surface_w.as_f64()),
        x0 + rect_w / 2.0,
        dim_y - 8.0,
        10.0,
    );

    // Height dimension: extension line + rotated label at the rect's
    // right edge.
    let dim_x = x0 + rect_w + 6.0;
    cr.set_source_rgba(0.8, 0.8, 0.8, 0.6);
    cr.move_to(dim_x, y0);
    cr.line_to(dim_x, y0 + rect_h);
    for y in [y0, y0 + rect_h] {
        cr.move_to(dim_x - 3.0, y);
        cr.line_to(dim_x + 3.0, y);
    }
    let _ = cr.stroke();
    cr.set_source_rgba(0.85, 0.85, 0.85, 0.9);
    let height_label = format!("{:.0} mm", surface_h.as_f64());
    cr.set_font_size(10.0);
    if let Ok(extents) = cr.text_extents(&height_label) {
        let _ = cr.save();
        cr.translate(dim_x + 10.0, y0 + rect_h / 2.0);
        cr.rotate(FRAC_PI_2);
        cr.move_to(-extents.width() / 2.0, 0.0);
        let _ = cr.show_text(&height_label);
        let _ = cr.restore();
    }

    // Resolution below the rect.
    centered_text(
        cr,
        &format!("{:.2} × {:.2}/mm", cal.x_res.as_f64(), cal.y_res.as_f64()),
        x0 + rect_w / 2.0,
        y0 + rect_h + 12.0,
        10.0,
    );

    // Display rotation footnote (Deg0 leaves no trace - the sketch
    // then already reads like the native panel).
    if rotation != DisplayRotation::Deg0 {
        cr.set_source_rgba(0.7, 0.7, 0.7, 0.8);
        cr.set_font_size(10.0);
        cr.move_to(4.0, height - 6.0);
        let _ = cr.show_text(&format!("{rotation}°"));
    }

    // Vendor + model centered in the surface, whitespace stripped
    // (the kernel space-pads names like "ILITEK       ILITEK-TOUCH")
    // - the vendor sits smaller and dimmed above the bold model;
    // either shrinks when it would overflow the rect.
    if let Some(name) = s.device_info.as_ref().and_then(|info| info.name.as_deref()) {
        let (vendor, model) = split_device_name(name);
        let center_x = x0 + rect_w / 2.0;
        let center_y = y0 + rect_h / 2.0;
        match vendor {
            Some(vendor) => {
                cr.select_font_face(
                    "Sans",
                    gtk4::cairo::FontSlant::Normal,
                    gtk4::cairo::FontWeight::Bold,
                );
                cr.set_source_rgba(0.92, 0.93, 0.96, 0.9);
                centered_text(
                    cr,
                    &model,
                    center_x,
                    center_y + 10.0,
                    fit_text_size(cr, &model, 14.0, rect_w - 12.0),
                );
                cr.select_font_face(
                    "Sans",
                    gtk4::cairo::FontSlant::Normal,
                    gtk4::cairo::FontWeight::Normal,
                );
                cr.set_source_rgba(0.92, 0.93, 0.96, 0.65);
                centered_text(
                    cr,
                    &vendor,
                    center_x,
                    center_y - 10.0,
                    fit_text_size(cr, &vendor, 11.0, rect_w - 12.0),
                );
            }
            None => {
                cr.select_font_face(
                    "Sans",
                    gtk4::cairo::FontSlant::Normal,
                    gtk4::cairo::FontWeight::Bold,
                );
                cr.set_source_rgba(0.92, 0.93, 0.96, 0.9);
                centered_text(
                    cr,
                    &model,
                    center_x,
                    center_y,
                    fit_text_size(cr, &model, 14.0, rect_w - 12.0),
                );
            }
        }
    }
}

/// The `font_size` shrunk until `text` fits `max_width` (floored at
/// 6 px) - measured against the currently selected font face.
fn fit_text_size(cr: &gtk4::cairo::Context, text: &str, font_size: f64, max_width: f64) -> f64 {
    cr.set_font_size(font_size);
    match cr.text_extents(text) {
        Ok(extents) if extents.width() > max_width => {
            (font_size * max_width / extents.width()).max(6.0)
        }
        _ => font_size,
    }
}

/// Draws `text` centered on `(x, y)` in `font_size`.
fn centered_text(cr: &gtk4::cairo::Context, text: &str, x: f64, y: f64, font_size: f64) {
    cr.set_font_size(font_size);
    if let Ok(extents) = cr.text_extents(text) {
        cr.move_to(x - extents.width() / 2.0, y + extents.height() / 4.0);
        let _ = cr.show_text(text);
    }
}

/// Writes the [`DeviceInfo`] rows - ranges show the raw axis span
/// (`min–max`), resolution the units-per-mm conversion factor.
fn fill_device_rows(
    name: &Label,
    resolution: &Label,
    x_range: &Label,
    y_range: &Label,
    info: &DeviceInfo,
) {
    name.set_label(&match info.name.as_deref() {
        Some(name) => match split_device_name(name) {
            // Vendor and model shown separated - the kernel
            // space-pads device names.
            (Some(vendor), model) => format!("{vendor} · {model}"),
            (None, model) => model,
        },
        None => "–".to_string(),
    });
    resolution.set_label(&match (info.x_res, info.y_res) {
        (Some(x), Some(y)) => format!("{:.2} × {:.2}/mm", x.as_f64(), y.as_f64()),
        _ => "–".to_string(),
    });
    x_range.set_label(&range_label(info.x_min, info.x_max));
    y_range.set_label(&range_label(info.y_min, info.y_max));
}

/// Splits the kernel device name into vendor and model: the first
/// whitespace run delimits them (the kernel space-pads names -
/// `"ILITEK       ILITEK-TOUCH"` → `("ILITEK", "ILITEK-TOUCH")`).
/// Both parts come back whitespace-stripped; a single-token name
/// yields no vendor.
fn split_device_name(name: &str) -> (Option<String>, String) {
    let mut parts = name.split_whitespace();
    let Some(first) = parts.next() else {
        return (None, String::new());
    };
    let model: String = parts.collect();
    if model.is_empty() {
        (None, first.to_string())
    } else {
        (Some(first.to_string()), model)
    }
}

/// The `min–max` label for a raw axis range, `–` when unknown.
fn range_label(
    min: Option<tangible_objects_model::RawAxisValue>,
    max: Option<tangible_objects_model::RawAxisValue>,
) -> String {
    match (min, max) {
        (Some(min), Some(max)) => format!("{:.0} – {:.0}", min.as_f64(), max.as_f64()),
        _ => "–".to_string(),
    }
}

/// Appends a `label | value` row to `grid` at data index `row` (grid
/// row `row * 2 + 1`, after the top border) plus the horizontal line
/// under it; returns the value label so the refresh tick can rewrite
/// it.
fn add_row(grid: &Grid, row: i32, name: &str) -> Label {
    let name_label = Label::new(Some(name));
    name_label.set_halign(Align::Start);
    name_label.set_opacity(0.6);
    let value = Label::new(Some("–"));
    value.set_halign(Align::End);
    let grid_row = row * 2 + 1;
    grid.attach(&name_label, 0, grid_row, 1, 1);
    grid.attach(&value, 2, grid_row, 1, 1);
    grid.attach(
        &Separator::new(Orientation::Horizontal),
        0,
        grid_row + 1,
        3,
        1,
    );
    value
}
