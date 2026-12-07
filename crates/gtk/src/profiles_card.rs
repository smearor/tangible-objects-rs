//! The profiles card - the loaded figure profiles (name, owner,
//! enabled state, current surface position) as a movable card on the
//! `FloatingBoard` (concepts/planned/GUI.md §3).

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use gtk4::Align;
use gtk4::Box as GtkBox;
use gtk4::Button;
use gtk4::ColorDialog;
use gtk4::ColorDialogButton;
use gtk4::DrawingArea;
use gtk4::Grid;
use gtk4::Label;
use gtk4::Orientation;
use gtk4::ToggleButton;
use gtk4::glib::ControlFlow;
use gtk4::glib::SignalHandlerId;
use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;
use i18n_embed_fl::fl;
use smearor_commons_color::Color;
use smearor_commons_drawing::CairoTarget;
use smearor_commons_drawing::DrawIndicatorOps;
use smearor_commons_drawing::StatusDot;
use smearor_commons_geometry::Circle;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::Size;
use smearor_commons_geometry::Vec2;
use tangible_objects_model::FigureColor;
use tangible_objects_model::PatternId;
use tangible_objects_model::PatternName;
use tangible_objects_model::PinCount;
use tangible_objects_model::TouchPointSlot;
use tangible_objects_runtime::ControlCommand;

use crate::folded_badge::count_badge;
use crate::language_loader;
use crate::metrics_card::meter_area;
use crate::scene_palette::SceneColor;
use crate::shared_state::SharedState;
use crate::shared_state::send_command;

/// Widgets of one profile row - kept across ticks so only the
/// volatile cells rewrite.
struct ProfileRow {
    /// The profile this row displays.
    id: PatternId,
    /// Editable name cell - the Save button commits changed texts
    /// as renames.
    name: gtk4::Entry,
    /// Pin-state dots - one per figure pin, colored by this frame's
    /// binding status, bound slot IDs underneath.
    pins: DrawingArea,
    /// Registering application cell.
    owner: Label,
    /// Enable toggle - sends `SetProfileEnabled`.
    enabled: ToggleButton,
    /// `toggled` connection - the sync blocks it while writing the
    /// button so `set_active` cannot echo `SetProfileEnabled` back to
    /// the device loop.
    enabled_signal: SignalHandlerId,
    /// Toggle the user requested (`SetProfileEnabled` was sent) but
    /// `s.profiles` has not confirmed yet - the sync leaves the
    /// button alone while it pends so it cannot snap back.
    enabled_pending: Rc<Cell<Option<(bool, Instant)>>>,
    /// Color preview + picker - sends `SetProfileColor`.
    color: gtk4::ColorDialogButton,
    /// Current surface position cell.
    position: Label,
    /// Exact-match share meter - `Meter` fed from
    /// `SessionMetrics::patterns`, painted in the row's live accent
    /// color.
    match_meter: DrawingArea,
}

/// Builds the profiles-card content: a `Name | Owner | Enabled |
/// Position` grid refreshed from [`SharedState`] every 100 ms. Rows
/// rebuild only when the registered set changes; the volatile cells
/// (enabled flag, live position) update in place. The folded-content
/// badge shows `enabled/registered` profiles alongside the card body.
pub fn create_profiles_card(
    state: &Arc<Mutex<SharedState>>,
    profiles_dir: Option<PathBuf>,
) -> (GtkBox, GtkBox) {
    let grid = Grid::new();
    grid.set_column_spacing(10);
    grid.set_row_spacing(4);
    for (column, header) in [
        fl!(language_loader(), "col-name"),
        fl!(language_loader(), "col-points"),
        fl!(language_loader(), "col-owner"),
        fl!(language_loader(), "col-enabled"),
        fl!(language_loader(), "col-color"),
        fl!(language_loader(), "col-position"),
        fl!(language_loader(), "col-match"),
    ]
    .iter()
    .enumerate()
    {
        let label = Label::new(Some(header));
        label.set_halign(Align::Start);
        label.add_css_class("dim-label");
        grid.attach(&label, column as i32, 0, 1, 1);
    }

    let (badge, badge_count) = count_badge(
        "applications-games-symbolic",
        &fl!(language_loader(), "card-profiles-title"),
    );

    let rows: Rc<RefCell<Vec<ProfileRow>>> = Rc::new(RefCell::new(Vec::new()));
    let state_tick = state.clone();
    let rows_tick = rows.clone();
    let grid_tick = grid.clone();
    let last_signature = Rc::new(Cell::new(0u64));
    let mut last_stats: HashMap<PatternId, PatternStats> = HashMap::new();
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        let grid = &grid_tick;
        let s = match state_tick.lock() {
            Ok(s) => s,
            Err(_) => return ControlFlow::Continue,
        };
        // Pin dots and live positions read `tracked`/`matches`
        // (hot signature) - repaint only while it moves. The match
        // meters compare their drawn stats instead of the frame
        // counter: frames can stream without ever scoring a match
        // (a suppressed ghost contact does exactly that).
        let signature = s.hot_signature();
        let signature_changed = signature != last_signature.replace(signature);
        let enabled = s.profiles.iter().filter(|profile| profile.enabled).count();
        badge_count.set_label(&format!("{enabled} / {}", s.profiles.len()));
        let mut rows = rows_tick.borrow_mut();
        if rows
            .iter()
            .map(|row| row.id)
            .ne(s.profiles.iter().map(|profile| profile.pattern_id))
        {
            // Registration set changed - drop every data row below the
            // header and rebuild in `s.profiles` order.
            let row_count = rows.len() as i32;
            rows.clear();
            for _ in 0..row_count {
                grid.remove_row(1);
            }
            for (index, profile) in s.profiles.iter().enumerate() {
                let name = gtk4::Entry::new();
                name.set_text(profile.name.as_str());
                name.set_width_chars(14);
                // Pin-state dots: one `StatusDot` per pattern pin plus
                // the bound slot ID underneath - the live colors come
                // from this frame's match (see `pins_area`).
                let pins = pins_area(state_tick.clone(), profile.pattern_id, profile.num_points);
                let owner = Label::new(None);
                owner.set_halign(Align::Start);
                let enabled = ToggleButton::new();
                enabled.set_icon_name("object-select-symbolic");
                enabled.set_halign(Align::Start);
                let pattern_id = profile.pattern_id;
                let state_enabled = state_tick.clone();
                let enabled_pending = Rc::new(Cell::new(None));
                let enabled_signal = {
                    let enabled_pending = enabled_pending.clone();
                    enabled.connect_toggled(move |button| {
                        let active = button.is_active();
                        enabled_pending.set(Some((active, Instant::now())));
                        send_command(
                            &state_enabled,
                            ControlCommand::SetProfileEnabled {
                                id: pattern_id,
                                enabled: active,
                            },
                        );
                    })
                };
                let color = ColorDialogButton::new(Some(ColorDialog::new()));
                let accent = crate::draw::figure_color(profile.pattern_id);
                color.set_rgba(&accent.into());
                color.set_halign(Align::Start);
                let pattern_id_color = profile.pattern_id;
                let state_color = state_tick.clone();
                color.connect_notify_local(Some("rgba"), move |button, _| {
                    send_command(
                        &state_color,
                        ControlCommand::SetProfileColor {
                            id: pattern_id_color,
                            color: FigureColor::from(Color::<f64>::from(button.rgba())),
                        },
                    );
                });
                let position = Label::new(None);
                position.set_halign(Align::Start);
                // Fixed width - the live coordinate text varies in
                // length and would jitter the whole card otherwise.
                position.set_width_chars(12);
                position.set_ellipsize(EllipsizeMode::End);
                // Match-quality meter: `1 - avg match score` of this
                // pattern, in the row's live accent color (the same
                // lookup the color cell mirrors).
                let match_id = profile.pattern_id;
                let match_meter = meter_area(state_tick.clone(), move |s| {
                    let accent = s
                        .pattern_styles
                        .iter()
                        .find(|style| style.pattern_id == match_id)
                        .and_then(|style| style.color)
                        .map(|color| color.0)
                        .unwrap_or_else(|| crate::draw::figure_color(match_id));
                    let share = s
                        .profiles
                        .iter()
                        .find(|profile| profile.pattern_id == match_id)
                        .and_then(|profile| pattern_stats(s, &profile.name).avg_score())
                        .map(|avg| (1.0 - avg).clamp(0.0, 1.0))
                        .unwrap_or(0.0);
                    (share, accent)
                });
                match_meter.set_valign(Align::Center);
                let row = index as i32 + 1;
                grid.attach(&name, 0, row, 1, 1);
                grid.attach(&pins, 1, row, 1, 1);
                grid.attach(&owner, 2, row, 1, 1);
                grid.attach(&enabled, 3, row, 1, 1);
                grid.attach(&color, 4, row, 1, 1);
                grid.attach(&position, 5, row, 1, 1);
                grid.attach(&match_meter, 6, row, 1, 1);
                rows.push(ProfileRow {
                    id: profile.pattern_id,
                    name,
                    pins,
                    owner,
                    enabled,
                    enabled_signal,
                    enabled_pending,
                    color,
                    position,
                    match_meter,
                });
            }
        }
        for (profile, row) in s.profiles.iter().zip(rows.iter()) {
            // Sync the entry only while the user is not editing it -
            // a rewrite under an active cursor would drop keystrokes.
            if row.name.text() != profile.name.as_str() && !row.name.has_focus() {
                row.name.set_text(profile.name.as_str());
            }
            if signature_changed {
                row.pins.queue_draw();
            }
            // Reflect the live color (declared `color=` or a
            // `SetProfileColor` from elsewhere).
            let expected = s
                .pattern_styles
                .iter()
                .find(|style| style.pattern_id == profile.pattern_id)
                .and_then(|style| style.color)
                .map(|color| color.0)
                .unwrap_or_else(|| crate::draw::figure_color(profile.pattern_id));
            let current = row.color.rgba();
            let epsilon = 1.0 / 255.0;
            if (current.red() as f64 - expected.r).abs() > epsilon
                || (current.green() as f64 - expected.g).abs() > epsilon
                || (current.blue() as f64 - expected.b).abs() > epsilon
            {
                row.color.set_rgba(&expected.into());
            }
            row.owner.set_label(
                profile
                    .owner
                    .as_ref()
                    .map(|owner| owner.as_str())
                    .unwrap_or("–"),
            );
            // `set_active` emits `toggled` too - a write inside the
            // user's ~100 ms toggle window would re-fire the command
            // echo before the original ever confirmed. Skip writes
            // while a user toggle is unconfirmed and block the
            // handler around real syncs.
            let confirmed = match row.enabled_pending.get() {
                Some((requested, _)) if requested == profile.enabled => true,
                Some((_, at)) if at.elapsed() < Duration::from_millis(500) => false,
                _ => true,
            };
            if confirmed {
                row.enabled_pending.set(None);
                if row.enabled.is_active() != profile.enabled {
                    row.enabled.block_signal(&row.enabled_signal);
                    row.enabled.set_active(profile.enabled);
                    row.enabled.unblock_signal(&row.enabled_signal);
                }
            }
            if signature_changed {
                let position = s
                    .tracked
                    .iter()
                    .find(|tangible| tangible.pattern_id == profile.pattern_id)
                    .map(|tangible| format!("{:.0},{:.0} mm", tangible.center.x, tangible.center.y))
                    .unwrap_or_else(|| "–".to_string());
                row.position.set_label(&position);
            }
            // The meter draws `1 - avg match score` - the tooltip
            // carries the raw counters behind it.
            let stats = pattern_stats(&s, &profile.name);
            if last_stats.get(&profile.pattern_id) != Some(&stats) {
                last_stats.insert(profile.pattern_id, stats.clone());
                row.match_meter.set_tooltip_text(Some(&fl!(
                    language_loader(),
                    "profile-match-tip",
                    exact = stats.exact,
                    partial = stats.partial,
                    pins = stats.pins,
                    score = stats
                        .avg_score()
                        .map(|score| format!("{score:.2}"))
                        .unwrap_or_else(|| "–".to_string())
                )));
                row.match_meter.queue_draw();
            }
        }
        ControlFlow::Continue
    });

    // Persists the runtime `enabled`/`color` overrides of every row
    // back into the profile files (`SaveProfiles` drains through the
    // device loop like the switches' commands do). Name entries that
    // differ from the live name travel as renames - files move to
    // `<new-name>.toml` and the pattern keeps its `PatternId`.
    let save = Button::with_label(&fl!(language_loader(), "profiles-save"));
    save.set_halign(Align::End);
    let state_save = state.clone();
    let rows_save = rows.clone();
    save.connect_clicked(move |_| {
        let renames = {
            let Ok(s) = state_save.lock() else {
                return;
            };
            rows_save
                .borrow()
                .iter()
                .filter_map(|row| {
                    s.profiles
                        .iter()
                        .find(|profile| profile.pattern_id == row.id)
                        .filter(|profile| {
                            let text = row.name.text();
                            !text.is_empty() && text != profile.name.as_str()
                        })
                        .map(|profile| {
                            (
                                profile.pattern_id,
                                PatternName::new(row.name.text().as_str()),
                            )
                        })
                })
                .collect()
        };
        send_command(
            &state_save,
            ControlCommand::SaveProfiles {
                profiles_dir: profiles_dir.clone(),
                renames,
            },
        );
    });

    let body = GtkBox::new(Orientation::Vertical, 6);
    body.append(&grid);
    body.append(&save);
    (body, badge)
}

/// Summed per-pattern match counters - the exact-name entry plus the
/// "(partial)"-suffixed entry partial matches file under
/// (`TangiblePattern::build_match` formats `"{name} (partial)"`).
#[derive(Debug, Default, Clone, PartialEq)]
struct PatternStats {
    /// Exact-match frames.
    exact: u64,
    /// Partial-match frames.
    partial: u64,
    /// Pins claimed by missing-pin completion.
    pins: u32,
    /// Sum of the winning matches' normalized scores.
    score_total: f64,
    /// Frames that carried a score.
    scored: u64,
}

impl PatternStats {
    /// The mean normalized match score (`0` = perfect fit, `1` = at
    /// the tolerance edge) - `None` while no scored frame exists.
    fn avg_score(&self) -> Option<f64> {
        (self.scored > 0).then(|| self.score_total / self.scored as f64)
    }
}

/// Sums a pattern's metric entries: the exact-name entry plus the
/// "(partial)"-suffixed one partial matches file under.
fn pattern_stats(s: &SharedState, name: &PatternName) -> PatternStats {
    let partial_name = PatternName::new(format!("{} (partial)", name.as_str()));
    let mut stats = PatternStats::default();
    for key in [name.clone(), partial_name] {
        if let Some(pattern) = s.metrics.patterns.get(&key) {
            stats.exact += pattern.exact_match_frames.as_u64();
            stats.partial += pattern.partial_match_frames.as_u64();
            stats.pins += pattern.claimed_pins.as_u32();
            stats.score_total += pattern.match_score_total;
            stats.scored += pattern.scored_frames.as_u64();
        }
    }
    stats
}

/// Horizontal pitch of one pin dot (dot + slot-id text column) in
/// the `points` column.
const PIN_DOT_PITCH: f64 = 22.0;
/// Radius of a pin dot.
const PIN_DOT_RADIUS: f64 = 6.0;
/// Baseline offset of the slot-id text under a pin dot.
const PIN_TEXT_BASELINE: f64 = 27.0;
/// Drawing height of the pins cell.
const PINS_HEIGHT: i32 = 30;

/// The `points` column cell - one `StatusDot` per pattern pin plus
/// the bound slot ID underneath. Green = pin matched this frame,
/// amber = pin claimed by missing-pin completion or bound via a
/// re-identified slot (churn), red = missing pin of a placed figure,
/// gray = figure not on the table. Bound pins order by slot -
/// `correspondence` (which touch is which reference pin) is only
/// solved on exact-win frames, not on incumbent re-matches.
fn pins_area(state: Arc<Mutex<SharedState>>, id: PatternId, num_points: PinCount) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_width(num_points.as_usize() as i32 * PIN_DOT_PITCH as i32);
    area.set_content_height(PINS_HEIGHT);
    let state_draw = state.clone();
    area.set_draw_func(move |_area, cr, width, height| {
        let Ok(s) = state_draw.lock() else {
            return;
        };
        // The pattern's strongest match this frame (a multi-instance
        // figure contributes its best single instance).
        let figure_match = s
            .matches
            .iter()
            .filter(|m| m.pattern_id == id)
            .max_by_key(|m| m.all_indices().count());
        // Bound slots `(slot, claimed)` - genuine contacts plus
        // missing-pin-completion claims, ordered by slot.
        let mut bound: Vec<(u32, bool)> = Vec::new();
        if let Some(m) = figure_match {
            for index in m.touch_indices.iter().copied() {
                if let Some(touch) = s.touches.get(index) {
                    bound.push((touch.slot.as_u32(), false));
                }
            }
            for index in m.claimed_indices.touch_indices() {
                if let Some(touch) = s.touches.get(index) {
                    bound.push((touch.slot.as_u32(), true));
                }
            }
        }
        bound.sort_unstable();
        bound.dedup();
        bound.truncate(num_points.as_usize());
        let placed = figure_match.is_some() || s.tracked.iter().any(|t| t.pattern_id == id);
        let mut target = CairoTarget::new(cr, Size::new(width.max(0) as u32, height.max(0) as u32));
        let center_y = PIN_DOT_RADIUS + 2.0;
        for index in 0..num_points.as_usize() {
            let center_x = PIN_DOT_PITCH / 2.0 + index as f64 * PIN_DOT_PITCH;
            let (color, halo, slot) = if !placed {
                (SceneColor::TouchDim.color(), false, None)
            } else if let Some(&(slot, claimed)) = bound.get(index) {
                let churn = s
                    .metrics
                    .slot_churn
                    .get(&TouchPointSlot::new(slot))
                    .map(|ids| ids.as_u32())
                    .unwrap_or(0);
                if claimed || churn > 1 {
                    (SceneColor::TouchUnstable.color(), true, Some(slot))
                } else {
                    (SceneColor::TouchStable.color(), false, Some(slot))
                }
            } else {
                (SceneColor::Error.color(), false, None)
            };
            let mut dot = StatusDot::new(
                Circle::new(Vec2::<Pixels>::new(center_x, center_y), PIN_DOT_RADIUS),
                color,
            );
            if halo {
                dot = dot.with_halo(color.with_alpha(0.3));
            }
            let _ = target.draw_status_dot(dot);
            if let Some(slot) = slot {
                let label = slot.to_string();
                let text_color = SceneColor::CoordText.color();
                cr.set_source_rgba(text_color.r, text_color.g, text_color.b, text_color.a);
                cr.set_font_size(8.0);
                if let Ok(extent) = cr.text_extents(&label) {
                    cr.move_to(center_x - extent.width() / 2.0, PIN_TEXT_BASELINE);
                    let _ = cr.show_text(&label);
                }
            }
        }
    });
    area
}
