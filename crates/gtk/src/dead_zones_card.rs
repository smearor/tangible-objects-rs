//! The dead-zones card - registered dead-zone points (name, position,
//! radius, active hit, enabled switch, remove button) plus an `Add`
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
use gtk4::Grid;
use gtk4::Label;
use gtk4::Orientation;
use gtk4::Switch;
use gtk4::ToggleButton;
use gtk4::glib::ControlFlow;
use gtk4::glib::SignalHandlerId;
use gtk4::prelude::*;
use i18n_embed_fl::fl;
use smearor_commons_geometry::Millimeters;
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
use crate::seats_card::crosshair_icon;
use crate::shared_state::SharedState;
use crate::shared_state::send_command;

/// Suppression radius a GUI-created dead zone takes (mm).
const DEAD_ZONE_RADIUS_MM: f64 = 20.0;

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
    /// Hit indicator - a touch currently inside the zone.
    hit: Label,
    /// Multitouch slot of the contact inside the zone.
    slot: Label,
    /// Tracking id of the contact inside the zone.
    id: Label,
    /// Suppression toggle - sends `SetDeadZoneEnabled` on user flips.
    enabled: Switch,
    /// `state-set` handler - blocked during sync writes.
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
        fl!(language_loader(), "dead-zone-hit"),
        fl!(language_loader(), "touch-slot"),
        fl!(language_loader(), "touch-id"),
        fl!(language_loader(), "col-enabled"),
        fl!(language_loader(), "seat-position"),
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
                Millimeters::new(DEAD_ZONE_RADIUS_MM),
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
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        let s = match state_tick.lock() {
            Ok(s) => s,
            Err(_) => return ControlFlow::Continue,
        };
        add_btn_tick.set_sensitive(s.single_touch().is_some());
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
                grid_tick.attach(&label, 0, 1, 9, 1);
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
                    let hit = Label::new(Some(""));
                    hit.set_halign(Align::Start);
                    let slot = Label::new(Some(""));
                    slot.set_halign(Align::Start);
                    let id = Label::new(Some(""));
                    id.set_halign(Align::Start);
                    let enabled = Switch::new();
                    enabled.set_halign(Align::Start);
                    let zone_name = (*name).clone();
                    let state_enabled = state_tick.clone();
                    let enabled_pending = Rc::new(Cell::new(None));
                    let enabled_signal = {
                        let enabled_pending = enabled_pending.clone();
                        enabled.connect_state_set(move |_, active| {
                            enabled_pending.set(Some((active, Instant::now())));
                            send_command(
                                &state_enabled,
                                ControlCommand::SetDeadZoneEnabled {
                                    name: zone_name.clone(),
                                    enabled: active,
                                },
                            );
                            gtk4::glib::Propagation::Proceed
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
                    grid_tick.attach(&hit, 3, grid_row, 1, 1);
                    grid_tick.attach(&slot, 4, grid_row, 1, 1);
                    grid_tick.attach(&id, 5, grid_row, 1, 1);
                    grid_tick.attach(&enabled, 6, grid_row, 1, 1);
                    grid_tick.attach(&position_toggle, 7, grid_row, 1, 1);
                    grid_tick.attach(&remove, 8, grid_row, 1, 1);
                    rows.push(DeadZoneRow {
                        name: (*name).clone(),
                        name_entry,
                        position,
                        radius,
                        hit,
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
            row.hit.set_label(if hits.is_empty() { "" } else { "●" });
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
            // Switch sync: skip writes while a user flip waits for
            // engine confirmation (~500 ms); a sync write inside the
            // toggle window would eat the `state-set` before the
            // command ever sends. Block the handler around real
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
