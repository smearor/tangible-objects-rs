//! The field-sets card - the registered field sets (editable name,
//! owner, window anchor, policy cycler, field/occupancy counts,
//! enabled toggle, overlay toggle, remove button) plus `Add`/`Save`
//! buttons for session-scoped editing as a movable card on the
//! `FloatingBoard` (concepts/planned/GUI.md §3).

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
use gtk4::prelude::*;
use i18n_embed_fl::fl;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Pixels;
use tangible_objects_model::Field;
use tangible_objects_model::FieldName;
use tangible_objects_model::FieldPolicy;
use tangible_objects_model::FieldSet;
use tangible_objects_model::FieldSetName;
use tangible_objects_model::Lifetime;
use tangible_objects_model::Region;
use tangible_objects_model::Registration;
use tangible_objects_model::Shape;
use tangible_objects_model::WindowAnchor;
use tangible_objects_model::default_stability;
use tangible_objects_runtime::ControlCommand;
use tokio::sync::oneshot;

use crate::folded_badge::count_badge;
use crate::language_loader;
use crate::metrics_card::meter_area_sized;
use crate::scene_palette::SceneColor;
use crate::seats_card::crosshair_icon;
use crate::shared_state::SharedState;
use crate::shared_state::send_command;

/// Grid column count - the empty-state label spans them all.
const COLUMN_COUNT: i32 = 9;
/// Occupancy-meter strip extent - the per-row occupied share cell.
const OCCUPANCY_METER_WIDTH: Pixels<i32> = Pixels::new(56);
const OCCUPANCY_METER_HEIGHT: Pixels<i32> = Pixels::new(14);
/// Fixed char width of the editable name cell.
const NAME_ENTRY_CHARS: i32 = 14;
/// Edge length of the square field a GUI-created set gets - a
/// finger-sized pad around the add-touch.
const NEW_FIELD_SIZE: Millimeters = Millimeters::new(60.0);

/// The effective `(policy, suppress)` pair the cycle button shows.
type PolicyState = (FieldPolicy, bool);

/// Widgets of one field-set row - kept across ticks so only the
/// volatile cells rewrite.
struct FieldSetRowWidgets {
    /// The set this row displays.
    name: FieldSetName,
    /// Editable name cell - Enter or focus leave sends
    /// `RenameFieldSet`; the sync only rewrites it unfocused so an
    /// in-progress edit is never dropped.
    name_entry: gtk4::Entry,
    /// Registering application cell.
    owner: Label,
    /// Policy cycle button - each click sends `SetFieldSetPolicy`
    /// with the next state (`suppress` -> `suppressed` ->
    /// `passthrough`).
    policy: Button,
    /// Last requested or confirmed `(policy, suppress)` - the
    /// click handler reads it to pick the next cycle step.
    policy_state: Rc<Cell<PolicyState>>,
    /// Click awaiting engine confirmation (500 ms window) - the
    /// sync leaves the optimistic icon alone while it pends.
    policy_pending: Rc<Cell<Option<(PolicyState, Instant)>>>,
    /// Occupancy meter - the occupied share of the set's fields; the
    /// tick queues a redraw while frames move and carries the
    /// `occupied/total` tooltip.
    occupancy: DrawingArea,
    /// Enable toggle - sends `SetFieldSetEnabled` on user flips.
    enabled: ToggleButton,
    /// `toggled` connection - the sync blocks it while writing the
    /// button so `set_active` cannot echo `SetFieldSetEnabled` back
    /// to the device loop.
    enabled_signal: SignalHandlerId,
    /// Toggle the user requested (`SetFieldSetEnabled` was sent) but
    /// `s.field_set_rows` has not confirmed yet - the sync leaves
    /// the button alone while it pends so it cannot snap back.
    enabled_pending: Rc<Cell<Option<(bool, Instant)>>>,
    /// Overlay toggle - writes the set's name into
    /// `s.field_set_wanted`/`s.field_set_hidden`, the visibility
    /// sets `draw_fields` applies over the `fields_visible` master.
    positioning: ToggleButton,
    /// `toggled` connection - the row-sync blocks it while
    /// mirroring the visibility formula back into the button.
    positioning_signal: SignalHandlerId,
}

/// Policy column: the effective contact handling of the set -
/// `passthrough` has precedence over `suppress`, so the flag only
/// reads as `suppressed` under the suppress policy.
fn policy_label(policy: FieldPolicy, suppress: bool) -> String {
    match (policy, suppress) {
        (FieldPolicy::Passthrough, _) => fl!(language_loader(), "field-policy-passthrough"),
        (_, true) => fl!(language_loader(), "field-policy-suppressed"),
        (_, false) => fl!(language_loader(), "field-policy-suppress"),
    }
}

/// Policy icon: an eye for contacts visible to the OS (suppress
/// policy without the flag), a concealed eye when they are withheld
/// (`suppress = true`), an arrow for contacts flowing through
/// unfiltered (`passthrough`).
fn policy_icon(policy: FieldPolicy, suppress: bool) -> &'static str {
    match (policy, suppress) {
        (FieldPolicy::Passthrough, _) => "go-next-symbolic",
        (_, true) => "view-conceal-symbolic",
        (_, false) => "view-reveal-symbolic",
    }
}

/// Next step of the policy cycle: contacts visible (`suppress`
/// policy) -> withheld (`suppress` flag) -> unfiltered
/// (`passthrough`) -> back to visible.
fn next_policy_state(policy: FieldPolicy, suppress: bool) -> PolicyState {
    match (policy, suppress) {
        (FieldPolicy::Passthrough, _) => (FieldPolicy::Suppress, false),
        (_, true) => (FieldPolicy::Passthrough, false),
        (_, false) => (FieldPolicy::Suppress, true),
    }
}

/// Window column: the anchor's screen offset plus the window extent
/// when the fields are normalized, `–` for screen-absolute sets.
fn window_label(window: &Option<WindowAnchor>) -> String {
    match window {
        Some(anchor) => match (anchor.width, anchor.height) {
            (Some(width), Some(height)) => format!(
                "{:.0},{:.0} ({:.0}×{:.0})",
                anchor.x_offset.as_f64(),
                anchor.y_offset.as_f64(),
                width.as_f64(),
                height.as_f64()
            ),
            _ => format!(
                "{:.0},{:.0}",
                anchor.x_offset.as_f64(),
                anchor.y_offset.as_f64()
            ),
        },
        None => "–".to_string(),
    }
}

/// Builds the field-sets-card content: a `Name | Owner | Window |
/// Policy | Fields | Occupancy | Enabled | Pos | Remove` grid
/// refreshed from [`SharedState`] every 100 ms. Rows rebuild only
/// when the registered sets change; the volatile cells (owner,
/// occupancy, enabled flag, Pos state) update in place. The Pos
/// toggle steers the set's field overlay through
/// `s.field_set_wanted`/`s.field_set_hidden` - the same wanted/
/// hidden formula the dead-zone rings use, so the `fields_visible`
/// master restores exactly the previously open sets. The folded-
/// content badge shows `occupied/total` fields alongside the card
/// body.
pub fn create_field_sets_card(state: &Arc<Mutex<SharedState>>) -> (GtkBox, GtkBox) {
    let grid = Grid::new();
    grid.set_column_spacing(10);
    grid.set_row_spacing(4);
    for (column, header) in [
        fl!(language_loader(), "col-name"),
        fl!(language_loader(), "col-owner"),
        fl!(language_loader(), "field-set-window"),
        fl!(language_loader(), "field-set-policy"),
        fl!(language_loader(), "col-fields"),
        fl!(language_loader(), "field-set-occupancy"),
        fl!(language_loader(), "col-enabled"),
        fl!(language_loader(), "field-set-pos"),
        fl!(language_loader(), "field-set-remove"),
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
        "view-grid-symbolic",
        &fl!(language_loader(), "card-field-sets-title"),
    );

    // Adds and removals are session-scoped; the Save button commits
    // the whole current set via `PersistFieldSets` (writes store
    // files for live sets, deletes entries for removed ones).
    let save_btn = Button::with_label(&fl!(language_loader(), "field-set-save"));
    let state_save = state.clone();
    save_btn.connect_clicked(move |_| {
        send_command(&state_save, ControlCommand::PersistFieldSets);
    });
    // Armed only while exactly one touch is live - registers a
    // `NEW_FIELD_SIZE` square field centered on that contact.
    let add_btn = Button::with_label(&fl!(language_loader(), "field-set-add"));
    let state_add = state.clone();
    add_btn.connect_clicked(move |_| {
        let set = {
            let Ok(s) = state_add.lock() else {
                return;
            };
            let Some(touch) = s.single_touch() else {
                return;
            };
            let half = NEW_FIELD_SIZE.as_f64() / 2.0;
            FieldSet {
                name: FieldSetName::new(s.next_set_name()),
                window: None,
                stability: default_stability(),
                fields: vec![Field {
                    name: FieldName::new("field-1"),
                    shape: Shape::Rect(Region {
                        x_min: Millimeters::new(touch.pos.x - half),
                        y_min: Millimeters::new(touch.pos.y - half),
                        x_max: Millimeters::new(touch.pos.x + half),
                        y_max: Millimeters::new(touch.pos.y + half),
                    }),
                }],
                suppress: false,
                policy: FieldPolicy::default(),
                enabled: true,
            }
        };
        let (reply, _ignored) = oneshot::channel();
        send_command(
            &state_add,
            ControlCommand::Register {
                registration: Box::new(Registration::FieldSet(set)),
                owner: None,
                lifetime: Lifetime::Session,
                reply,
            },
        );
    });

    let rows: Rc<RefCell<Vec<FieldSetRowWidgets>>> = Rc::new(RefCell::new(Vec::new()));
    let state_tick = state.clone();
    let rows_tick = rows.clone();
    let grid_tick = grid.clone();
    let add_btn_tick = add_btn.clone();
    let empty_label = fl!(language_loader(), "field-sets-empty");
    let empty_shown = Rc::new(Cell::new(false));
    let last_signature = Rc::new(Cell::new(0u64));
    let last_frames = Rc::new(Cell::new(0u64));
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        let grid = &grid_tick;
        let mut s = match state_tick.lock() {
            Ok(s) => s,
            Err(_) => return ControlFlow::Continue,
        };
        add_btn_tick.set_sensitive(s.single_touch().is_some());
        badge_count.set_label(&format!("{} / {}", s.occupied_fields.0, s.field_count.0));
        // The occupancy meters read `s.field_set_rows` - repaint only
        // while the touch stream or the frame counter moves (a
        // debounced lift can confirm on an idle tick frame).
        let signature = s.hot_signature();
        let live_changed = signature != last_signature.replace(signature)
            || s.frames_moved(last_frames.replace(s.metrics.frames.as_u64()));
        let mut rows = rows_tick.borrow_mut();
        if rows
            .iter()
            .map(|row| row.name.as_str())
            .ne(s.field_set_rows.iter().map(|row| row.name.as_str()))
        {
            // Dead memory prunes with the roster - a re-added set
            // starts un-wanted and un-hidden.
            let live: Vec<String> = s
                .field_set_rows
                .iter()
                .map(|row| row.name.as_str().to_string())
                .collect();
            s.field_set_wanted.retain(|name| live.contains(name));
            s.field_set_hidden.retain(|name| live.contains(name));
            // Registration set changed - drop every data row below the
            // header and rebuild in `s.field_set_rows` order.
            let below_header = rows.len() + usize::from(empty_shown.get());
            rows.clear();
            for _ in 0..below_header {
                grid.remove_row(1);
            }
            empty_shown.set(false);
            if s.field_set_rows.is_empty() {
                let label = Label::new(Some(&empty_label));
                label.set_halign(Align::Start);
                label.set_opacity(0.5);
                grid.attach(&label, 0, 1, COLUMN_COUNT, 1);
                empty_shown.set(true);
            }
            for (index, set) in s.field_set_rows.iter().enumerate() {
                // Editable name cell - commits on Enter or focus
                // leave via `RenameFieldSet` (session-scoped until
                // Save persists). The overlay-visibility keys ride
                // along so an open set survives the rename.
                let name_entry = gtk4::Entry::new();
                name_entry.set_text(set.name.as_str());
                name_entry.set_halign(Align::Start);
                name_entry.set_width_chars(NAME_ENTRY_CHARS);
                let set_name = set.name.clone();
                let state_rename = state_tick.clone();
                let commit = Rc::new(move |entry: &gtk4::Entry| {
                    let new_name = entry.text().trim().to_string();
                    if new_name.is_empty() || new_name == set_name.as_str() {
                        return;
                    }
                    {
                        if let Ok(mut s) = state_rename.lock() {
                            if s.field_set_wanted.remove(set_name.as_str()) {
                                s.field_set_wanted.insert(new_name.clone());
                            }
                            if s.field_set_hidden.remove(set_name.as_str()) {
                                s.field_set_hidden.insert(new_name.clone());
                            }
                        }
                    }
                    send_command(
                        &state_rename,
                        ControlCommand::RenameFieldSet {
                            name: set_name.clone(),
                            new_name: FieldSetName::new(new_name),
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
                let owner = Label::new(None);
                owner.set_halign(Align::Start);
                let window = Label::new(Some(&window_label(&set.window)));
                window.set_halign(Align::Start);
                // Policy cycle button - click advances suppress ->
                // suppressed -> passthrough and sends the pair; the
                // icon updates optimistically while the row confirms.
                let policy = Button::from_icon_name(policy_icon(set.policy, set.suppress));
                policy.set_halign(Align::Start);
                policy.set_tooltip_text(Some(&policy_label(set.policy, set.suppress)));
                let policy_state = Rc::new(Cell::new((set.policy, set.suppress)));
                let policy_pending = Rc::new(Cell::new(None));
                let set_name = set.name.clone();
                let state_policy = state_tick.clone();
                {
                    let policy_state = policy_state.clone();
                    let policy_pending = policy_pending.clone();
                    policy.connect_clicked(move |button| {
                        let next = next_policy_state(policy_state.get().0, policy_state.get().1);
                        policy_state.set(next);
                        policy_pending.set(Some((next, Instant::now())));
                        button.set_icon_name(policy_icon(next.0, next.1));
                        button.set_tooltip_text(Some(&policy_label(next.0, next.1)));
                        send_command(
                            &state_policy,
                            ControlCommand::SetFieldSetPolicy {
                                name: set_name.clone(),
                                policy: next.0,
                                suppress: next.1,
                            },
                        );
                    });
                }
                let field_count = Label::new(Some(&set.field_count.to_string()));
                field_count.set_halign(Align::Start);
                // Occupancy strip - the set's occupied share, read
                // live like the dead-zone roster's hit-rate meter.
                let set_name_meter = set.name.clone();
                let occupancy = meter_area_sized(
                    state_tick.clone(),
                    move |s| {
                        // `pending_count` is the undebounced live
                        // read - a tap shorter than the tracker's
                        // stability window still flashes the meter.
                        let share = s
                            .field_set_rows
                            .iter()
                            .find(|row| row.name == set_name_meter)
                            .map(|row| row.pending_count as f64 / row.field_count.max(1) as f64)
                            .unwrap_or(0.0);
                        (share, SceneColor::Field.color())
                    },
                    OCCUPANCY_METER_WIDTH.as_raw(),
                    OCCUPANCY_METER_HEIGHT.as_raw(),
                );
                occupancy.set_valign(Align::Center);
                let enabled = ToggleButton::new();
                enabled.set_icon_name("object-select-symbolic");
                enabled.set_halign(Align::Start);
                let set_name = set.name.clone();
                let state_enabled = state_tick.clone();
                let enabled_pending = Rc::new(Cell::new(None));
                let enabled_signal = {
                    let enabled_pending = enabled_pending.clone();
                    enabled.connect_toggled(move |button| {
                        let active = button.is_active();
                        enabled_pending.set(Some((active, Instant::now())));
                        send_command(
                            &state_enabled,
                            ControlCommand::SetFieldSetEnabled {
                                name: set_name.clone(),
                                enabled: active,
                            },
                        );
                    })
                };
                let positioning = ToggleButton::new();
                positioning.set_child(Some(&crosshair_icon()));
                positioning.set_halign(Align::Start);
                positioning
                    .set_tooltip_text(Some(&fl!(language_loader(), "field-set-positioning")));
                let set_name = set.name.as_str().to_string();
                let state_positioning = state_tick.clone();
                let positioning_signal = positioning.connect_toggled(move |button| {
                    if let Ok(mut s) = state_positioning.lock() {
                        if button.is_active() {
                            s.field_set_wanted.insert(set_name.clone());
                            s.field_set_hidden.remove(&set_name);
                        } else {
                            s.field_set_wanted.remove(&set_name);
                            s.field_set_hidden.insert(set_name.clone());
                        }
                    }
                });
                let remove = Button::from_icon_name("user-trash-symbolic");
                let set_name = set.name.clone();
                let state_remove = state_tick.clone();
                remove.connect_clicked(move |_| {
                    send_command(
                        &state_remove,
                        ControlCommand::UnregisterFieldSet {
                            name: set_name.clone(),
                            // Session-scoped removal - the store
                            // file survives until Save commits it.
                            unpersist: false,
                        },
                    );
                });
                let row = index as i32 + 1;
                grid.attach(&name_entry, 0, row, 1, 1);
                grid.attach(&owner, 1, row, 1, 1);
                grid.attach(&window, 2, row, 1, 1);
                grid.attach(&policy, 3, row, 1, 1);
                grid.attach(&field_count, 4, row, 1, 1);
                grid.attach(&occupancy, 5, row, 1, 1);
                grid.attach(&enabled, 6, row, 1, 1);
                grid.attach(&positioning, 7, row, 1, 1);
                grid.attach(&remove, 8, row, 1, 1);
                rows.push(FieldSetRowWidgets {
                    name: set.name.clone(),
                    name_entry,
                    owner,
                    policy,
                    policy_state,
                    policy_pending,
                    occupancy,
                    enabled,
                    enabled_signal,
                    enabled_pending,
                    positioning,
                    positioning_signal,
                });
            }
        }
        for (set, row) in s.field_set_rows.iter().zip(rows.iter()) {
            // Rejected or reverted edits resync to the live name -
            // only while unfocused so typing is never dropped.
            if row.name_entry.text() != set.name.as_str() && !row.name_entry.has_focus() {
                row.name_entry.set_text(set.name.as_str());
            }
            // Policy cycle mirrors the enabled-toggle window - a
            // click keeps its optimistic icon until the row confirms
            // it (or the 500 ms window lapses).
            let confirmed = match row.policy_pending.get() {
                Some((requested, _)) if requested == (set.policy, set.suppress) => true,
                Some((_, at)) if at.elapsed() < Duration::from_millis(500) => false,
                _ => true,
            };
            if confirmed {
                row.policy_pending.set(None);
                let live = (set.policy, set.suppress);
                if row.policy_state.get() != live {
                    row.policy_state.set(live);
                    row.policy.set_icon_name(policy_icon(live.0, live.1));
                    row.policy
                        .set_tooltip_text(Some(&policy_label(live.0, live.1)));
                }
            }
            row.owner.set_label(
                set.owner
                    .as_ref()
                    .map(|owner| owner.as_str())
                    .unwrap_or("–"),
            );
            if live_changed {
                row.occupancy.queue_draw();
                row.occupancy.set_tooltip_text(Some(&fl!(
                    language_loader(),
                    "field-set-occupancy-tip",
                    occupied = (set.occupied_count as i64),
                    total = (set.field_count as i64)
                )));
            }
            // `set_active` emits `toggled` too - a write inside the
            // user's ~100 ms toggle window would re-fire the command
            // echo before the original ever confirmed. Skip writes
            // while a user flip is unconfirmed and block the handler
            // around real syncs.
            let confirmed = match row.enabled_pending.get() {
                Some((requested, _)) if requested == set.enabled => true,
                Some((_, at)) if at.elapsed() < Duration::from_millis(500) => false,
                _ => true,
            };
            if confirmed {
                row.enabled_pending.set(None);
                if row.enabled.is_active() != set.enabled {
                    row.enabled.block_signal(&row.enabled_signal);
                    row.enabled.set_active(set.enabled);
                    row.enabled.unblock_signal(&row.enabled_signal);
                }
            }
            // Pos toggle mirrors the overlay formula `draw_fields`
            // applies - master or `wanted` opens the set, `hidden`
            // closes it. The handler is blocked around the write so
            // a sync cannot echo a set mutation back (and cannot
            // deadlock on the held `s` lock).
            let overlay_visible = (s.fields_visible
                || s.field_set_wanted.contains(set.name.as_str()))
                && !s.field_set_hidden.contains(set.name.as_str());
            if row.positioning.is_active() != overlay_visible {
                row.positioning.block_signal(&row.positioning_signal);
                row.positioning.set_active(overlay_visible);
                row.positioning.unblock_signal(&row.positioning_signal);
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
    (body, badge)
}
