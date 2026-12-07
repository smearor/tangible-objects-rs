//! The dead-zones card - registered dead-zone points (name, position,
//! radius, session stats, active hit, enabled toggle, remove
//! button) plus an `Add`
//! button that registers a zone at the single active touch point.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use gtk4::Align;
use gtk4::Box as GtkBox;
use gtk4::Button;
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
use smearor_commons_drawing::CairoTarget;
use smearor_commons_drawing::DrawIndicatorOps;
use smearor_commons_drawing::StatusDot;
use smearor_commons_geometry::Circle;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::Size;
use smearor_commons_geometry::Vec2;
use tangible_objects_model::DeadZone;
use tangible_objects_model::DeadZoneName;
use tangible_objects_model::Lifetime;
use tangible_objects_model::Registration;
use tangible_objects_runtime::ControlCommand;
use tokio::sync::oneshot;

use crate::dead_zone_ring::RADIUS_MAX_MM;
use crate::dead_zone_ring::RADIUS_MIN_MM;
use crate::dead_zone_ring::RADIUS_STEP_MM;
use crate::dead_zone_ring::RingVisibility;
use crate::language_loader;
use crate::metrics_card::meter_area_sized;
use crate::scene_palette::SceneColor;
use crate::seats_card::crosshair_icon;
use crate::shared_state::SharedState;
use crate::shared_state::send_command;

/// Suppression radius a GUI-created dead zone takes.
const DEAD_ZONE_RADIUS: Millimeters = Millimeters::new(20.0);
/// Hit-dot strip extent and dot radius - the live "a contact
/// sits inside this zone" indicator.
const HIT_DOT_PITCH: Pixels<i32> = Pixels::new(16);
const HIT_DOT_RADIUS: Pixels = Pixels::new(5.0);
/// Stats-meter strip extent - the per-row hit-rate cell.
const STATS_METER_WIDTH: Pixels<i32> = Pixels::new(56);
const STATS_METER_HEIGHT: Pixels<i32> = Pixels::new(14);
/// Fixed char width of the Ø/max offset cells.
const STATS_OFFSET_CHARS: i32 = 5;
/// Fixed char width of the tracking-id cell.
const ID_CHARS: i32 = 4;

/// Widgets of one dead-zone row - kept across ticks so only the
/// volatile cells rewrite.
struct DeadZoneRow {
    /// The zone this row displays.
    name: DeadZoneName,
    /// Editable name cell - Enter or focus leave sends
    /// `RenameDeadZone`; the sync only rewrites it unfocused so an
    /// in-progress edit is never dropped.
    name_entry: gtk4::Entry,
    /// Surface position cell.
    position: Label,
    /// Suppression radius cell - a spin over the adjust bounds,
    /// sending `SetDeadZoneRadius`.
    radius: gtk4::SpinButton,
    /// `value-changed` handler - blocked during sync writes.
    radius_signal: SignalHandlerId,
    /// User spin awaiting engine confirmation (500 ms window).
    radius_pending: Rc<Cell<Option<(f64, Instant)>>>,
    /// Session-metric cells - the hit-rate meter and the Ø/max
    /// offset labels; the shared tooltip carries the full per-zone
    /// counters and the alternating-ghost hint.
    stats_rate: DrawingArea,
    stats_mean: Label,
    stats_max: Label,
    /// Hit indicator - a red `StatusDot` while a touch sits inside
    /// the zone; `hit_active` feeds its draw func.
    hit_dot: DrawingArea,
    /// Whether the dot renders - the tick refreshes the flag and
    /// queues the area on change.
    hit_active: Rc<Cell<bool>>,
    /// Multitouch slot of the contact inside the zone.
    slot: Label,
    /// Tracking id of the contact inside the zone.
    id: Label,
    /// Suppression toggle - sends `SetDeadZoneEnabled` on user flips.
    enabled: ToggleButton,
    /// `toggled` handler - blocked during sync writes.
    enabled_signal: SignalHandlerId,
    /// User flip awaiting engine confirmation (500 ms window).
    enabled_pending: Rc<Cell<Option<(bool, Instant)>>>,
    /// Ring-positioning toggle - opens the zone's annulus ring on
    /// the board; its state mirrors the ring's board visibility.
    positioning: ToggleButton,
}

/// Builds the dead-zones card content: one row per registered zone
/// (`Name | Position | Radius | Hit | Enabled | Position | Remove`)
/// plus the `Add` button - armed only while exactly one touch is
/// live, registering a `DEAD_ZONE_RADIUS_MM` zone at that contact's
/// position. The per-row crosshair toggle opens the zone's ring
/// card on the board through `visibility` (the same wanted/hidden
/// sets the master switch and the ring's Close satellite write).
/// Adds and removals stay session-scoped; the Save button commits
/// both to `dead_zones.d`.
pub fn create_dead_zones_card(
    state: &Arc<Mutex<SharedState>>,
    visibility: &RingVisibility,
) -> GtkBox {
    let grid = Grid::new();
    grid.set_column_spacing(12);
    grid.set_row_spacing(4);

    let headers = [
        fl!(language_loader(), "dead-zone-name"),
        fl!(language_loader(), "dead-zone-position"),
        fl!(language_loader(), "dead-zone-radius"),
        fl!(language_loader(), "dead-zone-rate"),
        fl!(language_loader(), "dead-zone-mean"),
        fl!(language_loader(), "dead-zone-max"),
        fl!(language_loader(), "dead-zone-hit"),
        fl!(language_loader(), "touch-slot"),
        fl!(language_loader(), "touch-id"),
        fl!(language_loader(), "col-enabled"),
        fl!(language_loader(), "dead-zone-pos"),
        fl!(language_loader(), "dead-zone-remove"),
    ];
    for (col, label) in headers.iter().enumerate() {
        let header = Label::new(Some(label));
        header.set_halign(Align::Start);
        header.set_opacity(0.6);
        grid.attach(&header, col as i32, 0, 1, 1);
    }

    // Adds and removals are session-scoped; the Save button commits
    // the whole current set via `PersistDeadZones` (writes store files
    // for live zones, deletes entries for removed ones).
    let save_btn = Button::with_label(&fl!(language_loader(), "dead-zone-save"));
    let state_save = state.clone();
    save_btn.connect_clicked(move |_| {
        send_command(&state_save, ControlCommand::PersistDeadZones);
    });
    let add_btn = Button::with_label(&fl!(language_loader(), "dead-zone-add"));
    let state_add = state.clone();
    add_btn.connect_clicked(move |_| {
        let zone = {
            let Ok(s) = state_add.lock() else {
                return;
            };
            let Some(touch) = s.single_touch() else {
                return;
            };
            DeadZone::new(
                DeadZoneName::new(s.next_zone_name()),
                touch.pos,
                DEAD_ZONE_RADIUS,
            )
        };
        let (reply, _ignored) = oneshot::channel();
        send_command(
            &state_add,
            ControlCommand::Register {
                registration: Box::new(Registration::DeadZone(zone)),
                owner: None,
                lifetime: Lifetime::Session,
                reply,
            },
        );
    });

    let rows: Rc<RefCell<Vec<DeadZoneRow>>> = Rc::new(RefCell::new(Vec::new()));
    let visibility = visibility.clone();
    let state_tick = state.clone();
    let rows_tick = rows.clone();
    let grid_tick = grid.clone();
    let add_btn_tick = add_btn.clone();
    let empty_label = fl!(language_loader(), "dead-zones-empty");
    let empty_shown = Rc::new(Cell::new(false));
    let last_signature = Rc::new(Cell::new(0u64));
    let last_frames = Rc::new(Cell::new(0u64));
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        let s = match state_tick.lock() {
            Ok(s) => s,
            Err(_) => return ControlFlow::Continue,
        };
        add_btn_tick.set_sensitive(s.single_touch().is_some());
        // The suppressed-contact indicators read
        // `unfiltered_touches` (hot signature), the hit stats
        // read `metrics.dead_zones` (frame counter) - update
        // only while either moves.
        let signature = s.hot_signature();
        let live_changed = signature != last_signature.replace(signature)
            || s.frames_moved(last_frames.replace(s.metrics.frames.as_u64()));
        let mut rows = rows_tick.borrow_mut();
        let names: Vec<&DeadZoneName> = s.dead_zones.iter().map(|zone| &zone.name).collect();
        let stale = rows.len() != names.len()
            || rows
                .iter()
                .zip(names.iter())
                .any(|(row, name)| row.name != **name);
        if stale {
            let below_header = rows.len() + usize::from(empty_shown.get());
            for _ in 0..below_header {
                grid_tick.remove_row(1);
            }
            rows.clear();
            empty_shown.set(false);
            if names.is_empty() {
                let label = Label::new(Some(&empty_label));
                label.set_halign(Align::Start);
                label.set_opacity(0.5);
                grid_tick.attach(&label, 0, 1, 12, 1);
                empty_shown.set(true);
            } else {
                for (row_index, name) in names.iter().enumerate() {
                    // Editable name cell - commits on Enter or focus
                    // leave via `RenameDeadZone` (session-scoped until
                    // Save persists). The ring-visibility key rides
                    // along so an open ring survives the rename.
                    let name_entry = gtk4::Entry::new();
                    name_entry.set_text(name.as_str());
                    name_entry.set_halign(Align::Start);
                    name_entry.set_width_chars(14);
                    let zone_name = (*name).clone();
                    let state_rename = state_tick.clone();
                    let wanted_rename = visibility.wanted.clone();
                    let hidden_rename = visibility.hidden.clone();
                    let commit = Rc::new(move |entry: &gtk4::Entry| {
                        let new_name = entry.text().trim().to_string();
                        if new_name.is_empty() || new_name == zone_name.as_str() {
                            return;
                        }
                        for set in [&wanted_rename, &hidden_rename] {
                            let mut set = set.borrow_mut();
                            if set.remove(zone_name.as_str()) {
                                set.insert(new_name.clone());
                            }
                        }
                        send_command(
                            &state_rename,
                            ControlCommand::RenameDeadZone {
                                name: zone_name.clone(),
                                new_name: DeadZoneName::new(new_name),
                            },
                        );
                    });
                    {
                        let commit = commit.clone();
                        name_entry.connect_activate(move |entry| commit(entry));
                    }
                    let focus = gtk4::EventControllerFocus::new();
                    {
                        let commit = commit.clone();
                        let name_entry = name_entry.clone();
                        focus.connect_leave(move |_| commit(&name_entry));
                    }
                    name_entry.add_controller(focus);
                    let position = Label::new(Some("–"));
                    position.set_halign(Align::Start);
                    // The radius is the row's only numeric control -
                    // a spin over the ring's adjust bounds; each
                    // value change sends `SetDeadZoneRadius`.
                    let radius =
                        gtk4::SpinButton::with_range(RADIUS_MIN_MM, RADIUS_MAX_MM, RADIUS_STEP_MM);
                    radius.set_digits(0);
                    radius.set_halign(Align::Start);
                    radius.set_tooltip_text(Some(&fl!(language_loader(), "dead-zone-radius-tip")));
                    let zone_name = (*name).clone();
                    let state_radius = state_tick.clone();
                    let radius_pending = Rc::new(Cell::new(None));
                    let radius_signal = {
                        let radius_pending = radius_pending.clone();
                        radius.connect_value_changed(move |spin| {
                            let value = spin.value();
                            radius_pending.set(Some((value, Instant::now())));
                            send_command(
                                &state_radius,
                                ControlCommand::SetDeadZoneRadius {
                                    name: zone_name.clone(),
                                    radius: Millimeters::new(value),
                                },
                            );
                        })
                    };
                    // Three stats cells - hit-rate meter, Ø and max
                    // offset - fixed widths so live numbers never
                    // shift the row. The meter reads the state live
                    // like the metrics card's strips.
                    let zone_name = (*name).clone();
                    let stats_rate = meter_area_sized(
                        state_tick.clone(),
                        move |s| {
                            let rate = s
                                .metrics
                                .dead_zones
                                .get(&zone_name)
                                .map(|metric| metric.hit_rate(s.metrics.frames).as_f64())
                                .unwrap_or(0.0);
                            (rate, SceneColor::Error.color())
                        },
                        STATS_METER_WIDTH.as_raw(),
                        STATS_METER_HEIGHT.as_raw(),
                    );
                    let stats_mean = Label::new(Some("–"));
                    stats_mean.set_halign(Align::Start);
                    stats_mean.set_width_chars(STATS_OFFSET_CHARS);
                    let stats_max = Label::new(Some("–"));
                    stats_max.set_halign(Align::Start);
                    stats_max.set_width_chars(STATS_OFFSET_CHARS);
                    let hit_active = Rc::new(Cell::new(false));
                    let hit_dot = hit_dot_area(hit_active.clone());
                    let slot = Label::new(Some(""));
                    slot.set_halign(Align::Start);
                    let id = Label::new(Some(""));
                    id.set_halign(Align::Start);
                    id.set_width_chars(ID_CHARS);
                    id.set_ellipsize(EllipsizeMode::End);
                    let enabled = ToggleButton::new();
                    enabled.set_icon_name("object-select-symbolic");
                    enabled.set_halign(Align::Start);
                    let zone_name = (*name).clone();
                    let state_enabled = state_tick.clone();
                    let enabled_pending = Rc::new(Cell::new(None));
                    let enabled_signal = {
                        let enabled_pending = enabled_pending.clone();
                        enabled.connect_toggled(move |button| {
                            let active = button.is_active();
                            enabled_pending.set(Some((active, Instant::now())));
                            send_command(
                                &state_enabled,
                                ControlCommand::SetDeadZoneEnabled {
                                    name: zone_name.clone(),
                                    enabled: active,
                                },
                            );
                        })
                    };
                    let position_toggle = ToggleButton::new();
                    position_toggle.set_child(Some(&crosshair_icon()));
                    position_toggle.set_halign(Align::Start);
                    position_toggle
                        .set_tooltip_text(Some(&fl!(language_loader(), "seat-position")));
                    let zone_name = (*name).clone();
                    let wanted_toggle = visibility.wanted.clone();
                    let hidden_toggle = visibility.hidden.clone();
                    position_toggle.connect_toggled(move |button| {
                        let key = zone_name.as_str().to_string();
                        if button.is_active() {
                            wanted_toggle.borrow_mut().insert(key.clone());
                            hidden_toggle.borrow_mut().remove(&key);
                        } else {
                            wanted_toggle.borrow_mut().remove(&key);
                            hidden_toggle.borrow_mut().insert(key);
                        }
                    });
                    let remove = Button::from_icon_name("user-trash-symbolic");
                    let zone_name = (*name).clone();
                    let state_remove = state_tick.clone();
                    remove.connect_clicked(move |_| {
                        send_command(
                            &state_remove,
                            ControlCommand::UnregisterDeadZone {
                                name: zone_name.clone(),
                                // Session-scoped removal - the store
                                // file survives until Save commits it.
                                unpersist: false,
                            },
                        );
                    });
                    let grid_row = (row_index + 1) as i32;
                    grid_tick.attach(&name_entry, 0, grid_row, 1, 1);
                    grid_tick.attach(&position, 1, grid_row, 1, 1);
                    grid_tick.attach(&radius, 2, grid_row, 1, 1);
                    grid_tick.attach(&stats_rate, 3, grid_row, 1, 1);
                    grid_tick.attach(&stats_mean, 4, grid_row, 1, 1);
                    grid_tick.attach(&stats_max, 5, grid_row, 1, 1);
                    grid_tick.attach(&hit_dot, 6, grid_row, 1, 1);
                    grid_tick.attach(&slot, 7, grid_row, 1, 1);
                    grid_tick.attach(&id, 8, grid_row, 1, 1);
                    grid_tick.attach(&enabled, 9, grid_row, 1, 1);
                    grid_tick.attach(&position_toggle, 10, grid_row, 1, 1);
                    grid_tick.attach(&remove, 11, grid_row, 1, 1);
                    rows.push(DeadZoneRow {
                        name: (*name).clone(),
                        name_entry,
                        position,
                        radius,
                        stats_rate,
                        stats_mean,
                        stats_max,
                        hit_dot,
                        hit_active,
                        slot,
                        id,
                        enabled,
                        enabled_signal,
                        enabled_pending,
                        radius_signal,
                        radius_pending,
                        positioning: position_toggle,
                    });
                }
            }
        }
        for (row, zone) in rows.iter().zip(s.dead_zones.iter()) {
            // Rejected or reverted edits resync to the live name -
            // only while unfocused so typing is never dropped.
            if row.name_entry.text() != zone.name.as_str() && !row.name_entry.has_focus() {
                row.name_entry.set_text(zone.name.as_str());
            }
            row.position
                .set_label(&format!("{:.0},{:.0} mm", zone.center.x, zone.center.y));
            // Radius sync mirrors the enabled-switch window: skip
            // writes while a user spin waits for confirmation, block
            // the handler around real syncs so they don't echo a
            // `SetDeadZoneRadius` back.
            let confirmed = match row.radius_pending.get() {
                Some((requested, _)) if (requested - zone.radius.as_f64()).abs() < 0.01 => true,
                Some((_, at)) if at.elapsed() < Duration::from_millis(500) => false,
                _ => true,
            };
            if confirmed {
                row.radius_pending.set(None);
                if (row.radius.value() - zone.radius.as_f64()).abs() > 0.01 {
                    row.radius.block_signal(&row.radius_signal);
                    row.radius.set_value(zone.radius.as_f64());
                    row.radius.unblock_signal(&row.radius_signal);
                }
            }
            if live_changed {
                // Stats cells: the meter redraws from live state, the
                // Ø/max labels carry one decimal; the shared tooltip
                // holds the counters, the silence age and the
                // alternating-ghost hint.
                match s.metrics.dead_zones.get(&zone.name) {
                    Some(metric) => {
                        let mean = metric
                            .mean_offset()
                            .map(|offset| format!("{:.1}", offset.as_f64()))
                            .unwrap_or_else(|| "–".to_string());
                        row.stats_mean.set_label(&mean);
                        row.stats_max
                            .set_label(&format!("{:.1}", metric.max_offset.as_f64()));
                        let silence = s.metrics.frames.as_u64().saturating_sub(
                            metric
                                .last_hit_frame
                                .map(|frame| frame.as_u64())
                                .unwrap_or(0),
                        );
                        let mut tip = fl!(
                            language_loader(),
                            "dead-zone-stats-tip",
                            hits = (metric.contacts.as_u32() as i64),
                            suppressed = (metric.suppressed.as_u32() as i64),
                            mean = mean.clone(),
                            max = format!("{:.1}", metric.max_offset.as_f64()),
                            first = metric
                                .first_hit_frame
                                .map(|frame| frame.as_u64() as i64)
                                .unwrap_or(0),
                            silence = (silence as i64),
                            transitions = (metric.transitions.as_u32() as i64),
                            ids = (metric.id_churn.as_u32() as i64),
                            tracked = (metric.hits_while_tracked.as_u64() as i64)
                        );
                        if let Some(partner) = alternating_partner(&s, zone) {
                            tip.push('\n');
                            tip.push_str(&fl!(
                                language_loader(),
                                "dead-zone-alternates",
                                zone = partner.as_str()
                            ));
                        }
                        row.stats_rate.set_tooltip_text(Some(&tip));
                        row.stats_mean.set_tooltip_text(Some(&tip));
                        row.stats_max.set_tooltip_text(Some(&tip));
                    }
                    None => {
                        row.stats_mean.set_label("–");
                        row.stats_max.set_label("–");
                        row.stats_rate.set_tooltip_text(None);
                        row.stats_mean.set_tooltip_text(None);
                        row.stats_max.set_tooltip_text(None);
                    }
                }
                row.stats_rate.queue_draw();
                // Disabled zones filter nothing - a contact inside one
                // is a normal touch, not a suppressed-zone hit.
                let hits: Vec<_> = if zone.enabled {
                    s.unfiltered_touches
                        .iter()
                        .filter(|t| zone.contains(&t.pos))
                        .collect()
                } else {
                    Vec::new()
                };
                let hit_active = !hits.is_empty();
                if row.hit_active.get() != hit_active {
                    row.hit_active.set(hit_active);
                    row.hit_dot.queue_draw();
                }
                row.slot.set_label(
                    &hits
                        .iter()
                        .map(|t| t.slot.as_u32().to_string())
                        .collect::<Vec<_>>()
                        .join(","),
                );
                row.id.set_label(
                    &hits
                        .iter()
                        .map(|t| t.tracking_id.as_i32().to_string())
                        .collect::<Vec<_>>()
                        .join(","),
                );
            }
            // Toggle sync: skip writes while a user flip waits for
            // engine confirmation (~500 ms); a sync write inside the
            // toggle window would re-fire the `toggled` echo before
            // the command ever sends. Block the handler around real
            // syncs so they don't fire a command back.
            let confirmed = match row.enabled_pending.get() {
                Some((requested, _)) if requested == zone.enabled => true,
                Some((_, at)) if at.elapsed() < Duration::from_millis(500) => false,
                _ => true,
            };
            if confirmed {
                row.enabled_pending.set(None);
                if row.enabled.is_active() != zone.enabled {
                    row.enabled.block_signal(&row.enabled_signal);
                    row.enabled.set_active(zone.enabled);
                    row.enabled.unblock_signal(&row.enabled_signal);
                }
            }
            // Ring toggle mirrors the visibility formula the ring
            // tick enforces - a Close satellite fold-back arrives
            // through `hidden` and untoggles the row. Borrows drop
            // before `set_active` re-fires the handler's
            // `borrow_mut`.
            let ring_visible = {
                let wanted = visibility.wanted.borrow();
                let hidden = visibility.hidden.borrow();
                (s.dead_zones_visible || wanted.contains(zone.name.as_str()))
                    && !hidden.contains(zone.name.as_str())
            };
            if row.positioning.is_active() != ring_visible {
                row.positioning.set_active(ring_visible);
            }
        }
        ControlFlow::Continue
    });

    let body = GtkBox::new(Orientation::Vertical, 6);
    body.append(&grid);
    let actions = GtkBox::new(Orientation::Horizontal, 6);
    actions.append(&add_btn);
    actions.append(&save_btn);
    body.append(&actions);
    body
}

/// Minimum hit-frames both zones need before the alternation ratio
/// means anything - below it, "never together" is noise.
const ALTERNATION_MIN_HITS: u64 = 10;
/// Alternation score at which the tooltip hints - `1 - cohits /
/// min(hits_a, hits_b)`: two spots firing often but almost never in
/// the same frame is one ghost wandering between them.
const ALTERNATION_THRESHOLD: f64 = 0.9;

/// The zone `zone` most plausibly alternates with - the partner
/// seasoned enough to compare, scored `1 - cohits/min(hits)`; a
/// pair never co-observed scores a perfect 1 (the cohits map only
/// records pairs that DID overlap). `None` without a partner above
/// the threshold.
fn alternating_partner(s: &SharedState, zone: &DeadZone) -> Option<DeadZoneName> {
    let hits = s.metrics.dead_zones.get(&zone.name)?.hit_frames.as_u64();
    if hits < ALTERNATION_MIN_HITS {
        return None;
    }
    s.metrics
        .dead_zones
        .iter()
        .filter(|(other, _)| *other != &zone.name)
        .filter_map(|(other, metric)| {
            let partner_hits = metric.hit_frames.as_u64();
            if partner_hits < ALTERNATION_MIN_HITS {
                return None;
            }
            let cohits = s
                .metrics
                .dead_zone_cohits
                .get(&zone.name)
                .and_then(|partners| partners.get(other))
                .map(|count| count.as_u64())
                .unwrap_or(0);
            let score = 1.0 - cohits as f64 / hits.min(partner_hits) as f64;
            (score >= ALTERNATION_THRESHOLD).then_some((other.clone(), score))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(partner, _)| partner)
}

/// The live hit indicator: a red `StatusDot` while `active` is set -
/// the roster-cell equivalent of the ring's red band flood.
fn hit_dot_area(active: Rc<Cell<bool>>) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_width(HIT_DOT_PITCH.as_raw());
    area.set_content_height(HIT_DOT_PITCH.as_raw());
    area.set_draw_func(move |_area, cr, width, height| {
        if !active.get() {
            return;
        }
        let mut target = CairoTarget::new(cr, Size::new(width.max(0) as u32, height.max(0) as u32));
        let _ = target.draw_status_dot(
            StatusDot::new(
                Circle::new(
                    Vec2::<Pixels>::new(f64::from(width) / 2.0, f64::from(height) / 2.0),
                    HIT_DOT_RADIUS.as_f64(),
                ),
                SceneColor::Error.color(),
            )
            .with_halo(SceneColor::Error.color().with_alpha(0.3)),
        );
    });
    area
}
