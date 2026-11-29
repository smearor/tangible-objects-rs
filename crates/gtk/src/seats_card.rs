//! The seats card - every claimed seat session's roster (seat name,
//! owner, marker profile, table side, edge fraction, radial
//! orientation) as a movable card on the `FloatingBoard`
//! (TANGIBLE_OBJECTS_TABLE_TOP_SEAT.md).

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use floating_board::BoundsMode;
use floating_board::Card;
use floating_board::CardAnchor;
use floating_board::CardCloseAction;
use floating_board::CardConfig;
use floating_board::CardContent;
use floating_board::CardGeometry;
use floating_board::CardId;
use floating_board::CardPosition;
use floating_board::CardSatellites;
use floating_board::CardShape;
use floating_board::ChromeElement;
use floating_board::ChromeSlot;
use floating_board::DragHandle;
use floating_board::FloatingBoard;
use floating_board::RadialConfig;
use floating_board::SatelliteConfig;
use floating_board::SatelliteDistribution;
use floating_board::SatelliteLayout;
use floating_board::SatelliteRotationMode;
use gtk4::Align;
use gtk4::Box as GtkBox;
use gtk4::Button;
use gtk4::DrawingArea;
use gtk4::Grid;
use gtk4::Image;
use gtk4::Label;
use gtk4::Orientation;
use gtk4::ToggleButton;
use gtk4::glib::ControlFlow;
use gtk4::prelude::*;
use i18n_embed_fl::fl;
use smearor_commons_color::Color;
use smearor_commons_geometry::Fraction;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::Rect;
use smearor_commons_geometry::Rotation;
use smearor_commons_geometry::RotationRad;
use smearor_commons_geometry::Vec2;
use smearor_commons_layout::SeatPose;
use smearor_commons_layout::TableAnchor;
use smearor_commons_layout::TableCorner;
use smearor_commons_layout::TableSide;
use tangible_objects_model::CORNER_SNAP;
use tangible_objects_model::Calibration;
use tangible_objects_model::DisplayRotation;
use tangible_objects_model::Owner;
use tangible_objects_model::SeatId;
use tangible_objects_model::SeatMarkerState;
use tangible_objects_model::SeatName;
use tangible_objects_model::SeatSessionName;
use tangible_objects_model::TableTopSeat;
use tangible_objects_runtime::AddSeatRequest;
use tangible_objects_runtime::ControlCommand;
use tokio::sync::oneshot;

use crate::dead_zone_ring::RingVisibility;
use crate::dead_zone_ring::ring;
use crate::draw::match_color;
use crate::draw::seat_edge_position;
use crate::folded_badge::count_badge;
use crate::language_loader;
use crate::scene_palette::SceneColor;
use crate::shared_state::SharedState;
use crate::shared_state::send_command;

/// The session the GUI claims for seats added from this card - the
/// command queue applies `ClaimSeatSession` before each `AddSeat`, so
/// the session exists (idempotent claim) even on a fresh board.
const GUI_SEAT_SESSION: &str = "gui";
/// Owner the GUI claims its seat session under.
const GUI_SEAT_OWNER: &str = "gui";

/// Id prefix of the per-seat marker-positioning rings - the seat id
/// suffix keys the card to its roster row (`seat-positioning-<id>`).
/// `card_layout` excludes the prefix from `gui-cards.toml` like the
/// dead-zone rings: position derives from the seat, never from saved
/// geometry.
pub(crate) const POSITIONING_ID_PREFIX: &str = "seat-positioning-";
/// Outer diameter of a positioning ring (px).
const POSITIONING_DIAMETER: f64 = 200.0;
/// Hole fraction of the positioning ring - the annulus hole frames
/// the seat's marker spot and passes picks through to the surface.
const POSITIONING_HOLE_RATIO: f64 = 0.35;
/// Position drift a sync may ignore before re-pinning (px).
const POSITIONING_DRIFT: f64 = 0.5;
/// Rotation drift a sync may ignore before re-pinning (rad).
const POSITIONING_ROTATION_DRIFT: f64 = 0.02;
/// Orientation step the ring's rotate satellites apply (rad) - 15°.
const ROTATE_STEP: f64 = std::f64::consts::PI / 12.0;
/// Card-local orbit angle the satellites cluster around - straight
/// up in the card's frame; `SatelliteRotationMode::KeepCardAngle`
/// carries them around with the ring's rotation.
const SATELLITE_TOP: f64 = -std::f64::consts::FRAC_PI_2;
/// Angular spread of the left/right satellites from the top center
/// (rad) - a tight 60° arc keeps the whole cluster near the top.
const SATELLITE_SPREAD: f64 = std::f64::consts::PI / 6.0;

/// Widgets of one seat row - kept across ticks so only the volatile
/// cells (pose, marker state) rewrite.
struct SeatRow {
    /// The seat this row displays - the rebuild key.
    id: SeatId,
    /// Seat name cell - editable (Enter or focus leave sends
    /// `update_seat`); dimmed while the marker is absent, read-only
    /// for foreign owners.
    name: gtk4::Entry,
    /// Session owner cell.
    owner: Label,
    /// Marker profile name cell - the localized `seat-virtual`
    /// placeholder for virtual seats.
    profile: Label,
    /// Organizational edge cell (`Bottom`/`Left`/`Top`/`Right`).
    side: Label,
    /// Fraction along the edge cell - `"–"` for unpinned offsets.
    fraction: Label,
    /// Radial orientation cell, degrees.
    rotation: Label,
    /// Marker-positioning toggle - opens the seat's annulus ring on
    /// the board; its state mirrors the ring's visibility formula.
    position: ToggleButton,
    /// Seat removal - session-scoped `RemoveSeat`.
    remove: Button,
}

/// The ring state one seat's positioning card was built for - name
/// and color changes rebuild the card, `was_visible` detects
/// external show/hide, `synced` is the last acknowledged geometry
/// of the bidirectional pose sync.
struct SeatRing {
    /// Marker color the face painted with - a marker (re)bind
    /// rebuilds the card.
    color: Color<f64>,
    /// Seat name the card title shows - a rename rebuilds it.
    name: String,
    /// Board visibility observed last tick - the edge detector for
    /// external show/hide (Close chrome, menu toggle).
    was_visible: bool,
    /// The ring geometry the sync last acknowledged `(x, y, angle)` -
    /// whichever side drifted from it wins: a user-moved ring sends
    /// `UpdateSeat`, an externally moved seat re-pins the ring.
    /// `None` pins fresh (new card or one re-shown after hiding).
    synced: Option<(f64, f64, f64)>,
}

/// Builds the seats-card content: a `Seat name | Owner | Profile name |
/// Table side | Fraction | Rotation | Position | Remove` grid
/// refreshed from [`SharedState`] every 100 ms. Rows rebuild only
/// when the seat set changes; the pose cells update in place. Every
/// live seat owns an `Annulus` ring card on the board - centered on
/// the seat's edge point, rotated onto its screen-mapped
/// orientation, and synced *bidirectionally*: a dragged or rotated
/// ring updates the seat via `UpdateSeat`. Ring visibility follows
/// the shared [`RingVisibility`] formula - the visualization
/// card's seats master switch plus per-seat wanted/hidden (row
/// toggle, ring Close chrome). The trash button removes the seat
/// session-scoped (only the session owner may remove). The
/// folded-content badge shows `anchored/total` seats alongside the
/// card body; folded it is a thumb-sized translucent FAB
/// (`.badge-fab`).
pub fn create_seats_card(
    state: &Arc<Mutex<SharedState>>,
    board: &FloatingBoard,
) -> (GtkBox, GtkBox) {
    let grid = Grid::new();
    grid.set_column_spacing(10);
    grid.set_row_spacing(4);
    for (column, header) in [
        fl!(language_loader(), "col-seat-name"),
        fl!(language_loader(), "col-owner"),
        fl!(language_loader(), "col-profile-name"),
        fl!(language_loader(), "col-side"),
        fl!(language_loader(), "col-fraction"),
        fl!(language_loader(), "col-rotation"),
        fl!(language_loader(), "seat-position"),
        fl!(language_loader(), "seat-remove"),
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
        "system-users-symbolic",
        &fl!(language_loader(), "card-seats-title"),
    );
    // Thumb-sized translucent FAB (`.badge-fab` in `lib.rs`'s
    // stylesheet) instead of a plain folded button.
    badge.add_css_class("badge-fab");

    // Add: a virtual seat anchored to the table edge nearest the
    // current single touch - same touch-positioned recipe as the
    // dead-zone card's `Add`.
    let add_button = Button::with_label(&fl!(language_loader(), "seat-add"));
    add_button.set_halign(Align::Start);
    let state_add = state.clone();
    add_button.connect_clicked(move |_| {
        let (name, pose) = {
            let Ok(s) = state_add.lock() else {
                return;
            };
            let (Some(touch), Some(calibration)) = (s.single_touch(), s.calibration) else {
                return;
            };
            (s.next_seat_name(), calibration.seat_pose_at(touch.pos))
        };
        let (reply, _ignored) = oneshot::channel();
        send_command(
            &state_add,
            ControlCommand::ClaimSeatSession {
                name: SeatSessionName::new(GUI_SEAT_SESSION),
                owner: Owner::new(GUI_SEAT_OWNER),
                reply,
            },
        );
        let (reply, _ignored) = oneshot::channel();
        send_command(
            &state_add,
            ControlCommand::AddSeat(Box::new(AddSeatRequest {
                session: SeatSessionName::new(GUI_SEAT_SESSION),
                owner: Owner::new(GUI_SEAT_OWNER),
                name: SeatName::new(name),
                marker: None,
                pose: Some(pose),
                reply,
            })),
        );
    });

    let rows: Rc<RefCell<Vec<SeatRow>>> = Rc::new(RefCell::new(Vec::new()));
    // The ring family's open/hidden sets - shared with the master
    // switch semantics `dead_zone_ring` documents.
    let visibility = RingVisibility::default();
    let rings: Rc<RefCell<HashMap<u32, SeatRing>>> = Rc::new(RefCell::new(HashMap::new()));
    let state_tick = state.clone();
    let board_tick = board.clone();
    let rows_tick = rows.clone();
    let grid_tick = grid.clone();
    let add_tick = add_button.clone();
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        let grid = &grid_tick;
        let s = match state_tick.lock() {
            Ok(s) => s,
            Err(_) => return ControlFlow::Continue,
        };
        add_tick.set_sensitive(s.single_touch().is_some() && s.calibration.is_some());
        // Session order is stable; each session's roster keeps its
        // declaration order - the flattened list is the card's row set.
        let seats = s
            .seat_sessions
            .iter()
            .flat_map(|session| session.seats.iter())
            .collect::<Vec<_>>();
        // The badge counts seats whose marker anchors the pose -
        // `Absent` seats keep a last pose but nobody sits there.
        let anchored = seats
            .iter()
            .filter(|seat| seat.state != SeatMarkerState::Absent)
            .count();
        badge_count.set_label(&format!("{anchored} / {}", seats.len()));
        let mut rows = rows_tick.borrow_mut();
        if rows
            .iter()
            .map(|row| row.id)
            .ne(seats.iter().map(|seat| seat.id))
        {
            // Seat set changed - drop every data row below the header
            // and rebuild in roster order.
            let row_count = rows.len() as i32;
            rows.clear();
            for _ in 0..row_count {
                grid.remove_row(1);
            }
            for (index, seat) in seats.iter().enumerate() {
                let seat_id = seat.id;
                // Editable name cell - Enter or focus leave renames
                // via `update_seat` (owner-gated like RemoveSeat).
                let name = gtk4::Entry::new();
                name.set_text(seat.name.as_str());
                name.set_width_chars(12);
                let state_rename = state_tick.clone();
                let commit = Rc::new(move |entry: &gtk4::Entry| {
                    let text = entry.text();
                    let text = text.trim();
                    if text.is_empty() {
                        return;
                    }
                    let (command, _ignored) = ControlCommand::update_seat(
                        seat_id,
                        Owner::new(GUI_SEAT_OWNER),
                        Some(SeatName::new(text)),
                        None,
                        None,
                    );
                    send_command(&state_rename, command);
                });
                {
                    let commit = commit.clone();
                    name.connect_activate(move |entry| commit(entry));
                }
                let focus = gtk4::EventControllerFocus::new();
                {
                    let commit = commit.clone();
                    let name = name.clone();
                    focus.connect_leave(move |_| commit(&name));
                }
                name.add_controller(focus);
                let owner = Label::new(None);
                let profile = Label::new(None);
                let side = Label::new(None);
                let fraction = Label::new(None);
                let rotation = Label::new(None);
                // Crosshair toggle: mounts the seat's
                // marker-positioning ring on the board. Its state
                // mirrors an already-open card across row rebuilds -
                // set before `connect_toggled` so the initial sync
                // does not re-fire the handler.
                let position = ToggleButton::new();
                position.set_child(Some(&crosshair_icon()));
                position.set_tooltip_text(Some(&fl!(language_loader(), "seat-position")));
                // Initial state mirrors the visibility formula - set
                // before `connect_toggled` so the sync does not
                // re-fire the handler.
                let seat_key = seat.id.as_u32().to_string();
                position.set_active(
                    (s.seats_visible || visibility.wanted.borrow().contains(&seat_key))
                        && !visibility.hidden.borrow().contains(&seat_key),
                );
                let remove = Button::from_icon_name("user-trash-symbolic");
                {
                    let wanted_toggle = visibility.wanted.clone();
                    let hidden_toggle = visibility.hidden.clone();
                    position.connect_toggled(move |button| {
                        if button.is_active() {
                            wanted_toggle.borrow_mut().insert(seat_key.clone());
                            hidden_toggle.borrow_mut().remove(&seat_key);
                        } else {
                            wanted_toggle.borrow_mut().remove(&seat_key);
                            hidden_toggle.borrow_mut().insert(seat_key.clone());
                        }
                    });
                }
                {
                    let state_remove = state_tick.clone();
                    remove.connect_clicked(move |_| {
                        let (reply, _ignored) = oneshot::channel();
                        send_command(
                            &state_remove,
                            ControlCommand::RemoveSeat {
                                seat: seat_id,
                                owner: Owner::new(GUI_SEAT_OWNER),
                                reply,
                            },
                        );
                    });
                }
                let row = index as i32 + 1;
                for (column, widget) in [
                    name.upcast_ref::<gtk4::Widget>(),
                    owner.upcast_ref(),
                    profile.upcast_ref(),
                    side.upcast_ref(),
                    fraction.upcast_ref(),
                    rotation.upcast_ref(),
                    position.upcast_ref(),
                    remove.upcast_ref(),
                ]
                .iter()
                .enumerate()
                {
                    widget.set_halign(Align::Start);
                    grid.attach(*widget, column as i32, row, 1, 1);
                }
                rows.push(SeatRow {
                    id: seat.id,
                    name,
                    owner,
                    profile,
                    side,
                    fraction,
                    rotation,
                    position,
                    remove,
                });
            }
        }
        // The positioning rings' pose source - same surface bounds
        // `draw_seats` anchors the overlay to.
        let seat_bounds = s.calibration.map(|cal| {
            s.device_info
                .as_ref()
                .and_then(|info| info.surface_bounds())
                .unwrap_or_else(|| {
                    Rect::new(
                        Vec2::<Millimeters>::ZERO,
                        Vec2::from_mm(cal.width_mm(), cal.height_mm()),
                    )
                })
        });
        for (seat, row) in seats.iter().zip(rows.iter()) {
            // Rejected or reverted edits resync to the live name -
            // only while unfocused so typing is never dropped.
            if row.name.text() != seat.name.as_str() && !row.name.has_focus() {
                row.name.set_text(seat.name.as_str());
            }
            // `update_seat` is owner-gated like RemoveSeat - foreign
            // owners read instead of silently failing.
            row.name.set_editable(seat.owner.as_str() == GUI_SEAT_OWNER);
            // Absent markers dim the whole row - mirrors the seat
            // overlay's alpha reduction while the marker is lifted.
            let absent = seat.state == SeatMarkerState::Absent;
            for cell in [
                row.name.upcast_ref::<gtk4::Widget>(),
                row.owner.upcast_ref::<gtk4::Widget>(),
                row.profile.upcast_ref::<gtk4::Widget>(),
                row.side.upcast_ref::<gtk4::Widget>(),
                row.fraction.upcast_ref::<gtk4::Widget>(),
                row.rotation.upcast_ref::<gtk4::Widget>(),
            ] {
                if absent {
                    cell.add_css_class("dim-label");
                } else {
                    cell.remove_css_class("dim-label");
                }
            }
            row.owner.set_label(seat.owner.as_str());
            let profile = seat
                .marker
                .map(|marker| {
                    s.profiles
                        .iter()
                        .find(|profile| profile.pattern_id == marker)
                        .map(|profile| profile.name.to_string())
                        .unwrap_or_else(|| marker.to_string())
                })
                .unwrap_or_else(|| fl!(language_loader(), "seat-virtual"));
            row.profile.set_label(&profile);
            row.side.set_label(&match seat.pose.seat.anchor {
                TableAnchor::Side(TableSide::Bottom) => fl!(language_loader(), "side-bottom"),
                TableAnchor::Side(TableSide::Left) => fl!(language_loader(), "side-left"),
                TableAnchor::Side(TableSide::Top) => fl!(language_loader(), "side-top"),
                TableAnchor::Side(TableSide::Right) => fl!(language_loader(), "side-right"),
                TableAnchor::Corner(TableCorner::BottomLeft) => {
                    fl!(language_loader(), "corner-bottom-left")
                }
                TableAnchor::Corner(TableCorner::BottomRight) => {
                    fl!(language_loader(), "corner-bottom-right")
                }
                TableAnchor::Corner(TableCorner::TopLeft) => {
                    fl!(language_loader(), "corner-top-left")
                }
                TableAnchor::Corner(TableCorner::TopRight) => {
                    fl!(language_loader(), "corner-top-right")
                }
            });
            row.fraction.set_label(
                &seat
                    .pose
                    .seat
                    .offset
                    .map(|offset| format!("{:.2}", offset.as_f64()))
                    .unwrap_or_else(|| "–".to_string()),
            );
            row.rotation
                .set_label(&format!("{:.0}°", seat.pose.orientation.to_degrees()));
            // Removal is owner-gated: the runtime rejects `RemoveSeat`
            // by anyone but the session owner, so foreign seats get a
            // dead button instead of a silent rejection.
            row.remove
                .set_sensitive(seat.owner.as_str() == GUI_SEAT_OWNER);
            // Ring reconcile: the seat owns a ring card whenever the
            // calibration maps it. Rebuild when the painted color or
            // the title's seat name changed - or the card vanished.
            let key = seat.id.as_u32();
            let key_str = key.to_string();
            let card_id = positioning_id(seat.id);
            let color = seat
                .marker
                .map(|id| match_color(&s.pattern_styles, id))
                .unwrap_or_else(|| SceneColor::Seat.color());
            let title = seat.name.as_str().to_string();
            let stale = match rings.borrow().get(&key) {
                Some(ring) => {
                    ring.color != color || ring.name != title || board_tick.card(&card_id).is_err()
                }
                None => true,
            };
            if stale && seat_bounds.is_some() {
                let desired = {
                    let wanted = visibility.wanted.borrow();
                    let hidden = visibility.hidden.borrow();
                    (s.seats_visible || wanted.contains(&key_str)) && !hidden.contains(&key_str)
                };
                let _ = board_tick.remove_card(&card_id);
                add_positioning_card(
                    &board_tick,
                    card_id.clone(),
                    &title,
                    color,
                    &state_tick,
                    seat.id,
                );
                let _ = board_tick.set_card_visible(&card_id, desired);
                rings.borrow_mut().insert(
                    key,
                    SeatRing {
                        color,
                        name: title,
                        was_visible: desired,
                        synced: None,
                    },
                );
            }
            let Ok(card) = board_tick.card(&card_id) else {
                // No card (no calibration): the row still mirrors the
                // formula - the toggle arms the ring, calibration
                // shows it.
                let armed = {
                    let wanted = visibility.wanted.borrow();
                    let hidden = visibility.hidden.borrow();
                    (s.seats_visible || wanted.contains(&key_str)) && !hidden.contains(&key_str)
                };
                if row.position.is_active() != armed {
                    row.position.set_active(armed);
                }
                continue;
            };
            // `Card::is_visible` is the widget's own GTK flag - the
            // board hides the scaling wrapper, so ask it instead.
            let actual = board_tick.is_card_visible(&card.id()).unwrap_or(false);
            let visible = {
                let mut wanted = visibility.wanted.borrow_mut();
                let mut hidden = visibility.hidden.borrow_mut();
                let was = rings
                    .borrow()
                    .get(&key)
                    .map(|ring| ring.was_visible)
                    .unwrap_or(false);
                if actual != was {
                    // A change the sets did not cause is external -
                    // the ring's Close chrome or the menu card's
                    // toggle - and folds back into hidden/wanted,
                    // the memory the master switch restores from.
                    if actual {
                        wanted.insert(key_str.clone());
                        hidden.remove(&key_str);
                    } else {
                        hidden.insert(key_str.clone());
                    }
                }
                let desired =
                    (s.seats_visible || wanted.contains(&key_str)) && !hidden.contains(&key_str);
                if actual != desired {
                    let _ = board_tick.set_card_visible(&card_id, desired);
                }
                desired
            };
            if let Some(ring) = rings.borrow_mut().get_mut(&key) {
                ring.was_visible = board_tick.is_card_visible(&card.id()).unwrap_or(false);
                // Hidden rings reset their sync - while invisible the
                // seat may have moved and the card cannot have been
                // dragged, so a re-shown ring pins fresh instead of
                // firing `UpdateSeat` from a stale geometry.
                if !visible {
                    ring.synced = None;
                }
            }
            if row.position.is_active() != visible {
                row.position.set_active(visible);
            }
            if !visible {
                continue;
            }
            // Pose sync, bidirectional: the seat's edge position and
            // screen-mapped orientation are the truth the ring pins
            // to - unless the ring itself drifted from the last
            // acknowledged geometry, which means the user dragged or
            // rotated it and the seat follows through `UpdateSeat`.
            if let (Some(cal), Some(bounds)) = (s.calibration, seat_bounds.as_ref()) {
                let center_mm = seat_edge_position(&seat.pose.seat, bounds);
                let center = cal.mm_to_screen(center_mm, s.canvas_size, s.rotation);
                let angle = seat_screen_angle(seat, center_mm, cal, s.canvas_size, s.rotation);
                let geometry = card.geometry();
                let seat_geo = (center.x, center.y, angle.as_f64());
                let card_geo = (
                    geometry.position.0.x,
                    geometry.position.0.y,
                    geometry.rotation.to_rotation_rad().as_f64(),
                );
                let synced = rings.borrow().get(&key).and_then(|ring| ring.synced);
                match synced {
                    Some(last) if geometry_differs(card_geo, last) => {
                        let pose =
                            card_seat_pose(&geometry, cal, bounds, s.canvas_size, s.rotation);
                        if let Some(handle) = &s.command_handle {
                            let (command, _ignored) = ControlCommand::update_seat(
                                seat.id,
                                Owner::new(GUI_SEAT_OWNER),
                                None,
                                None,
                                Some(pose),
                            );
                            handle.try_send_command(command).ok();
                        }
                        if let Some(ring) = rings.borrow_mut().get_mut(&key) {
                            ring.synced = Some(card_geo);
                        }
                    }
                    Some(last) if geometry_differs(seat_geo, last) => {
                        sync_positioning_card(&card, center, angle);
                        if let Some(ring) = rings.borrow_mut().get_mut(&key) {
                            ring.synced = Some(seat_geo);
                        }
                    }
                    Some(_) => {}
                    None => {
                        card.set_position(CardPosition::new(center));
                        card.set_rotation(Rotation::quantized(angle));
                        if let Some(ring) = rings.borrow_mut().get_mut(&key) {
                            ring.synced = Some(seat_geo);
                        }
                    }
                }
            }
        }
        // Rings of removed seats close with their row - the toggle
        // is gone, so the card drops out here; the memory sets and
        // the ring-state map prune with the roster.
        let live: HashSet<u32> = seats.iter().map(|seat| seat.id.as_u32()).collect();
        for card in board_tick.cards() {
            let id = card.id();
            if let Some(suffix) = id.as_str().strip_prefix(POSITIONING_ID_PREFIX)
                && suffix
                    .parse::<u32>()
                    .map(|parsed| !live.contains(&parsed))
                    .unwrap_or(false)
            {
                let _ = board_tick.remove_card(&id);
            }
        }
        rings.borrow_mut().retain(|key, _| live.contains(key));
        let live_names: HashSet<String> = live.iter().map(u32::to_string).collect();
        visibility
            .wanted
            .borrow_mut()
            .retain(|key| live_names.contains(key));
        visibility
            .hidden
            .borrow_mut()
            .retain(|key| live_names.contains(key));
        ControlFlow::Continue
    });

    let body = GtkBox::new(Orientation::Vertical, 6);
    body.append(&grid);
    body.append(&add_button);
    (body, badge)
}

/// The positioning card's id for a seat - `seat-positioning-<id>`.
fn positioning_id(seat: SeatId) -> CardId {
    CardId::new(format!("{POSITIONING_ID_PREFIX}{}", seat.as_u32()))
}

/// Mounts the seat's marker-positioning ring: an `Annulus` card
/// with header bar (title = seat name, Close chrome) the tick syncs
/// bidirectionally with the seat pose - the ring follows the seat,
/// and dragging or rotating the ring updates the seat via
/// `UpdateSeat`. Three satellites cluster at the ring's top
/// (`KeepCardAngle` carries the orbit with the card's rotation
/// while the widgets stay upright): rotate ±15° and aim at the
/// table center, each a seat-pose `UpdateSeat`. Closing through
/// the chrome hides the card (`CardCloseAction::Hide`), which
/// folds into `hidden` on the next sync and untoggles the row.
fn add_positioning_card(
    board: &FloatingBoard,
    id: CardId,
    title: &str,
    color: Color<f64>,
    state: &Arc<Mutex<SharedState>>,
    seat: SeatId,
) {
    if board.card(&id).is_ok() {
        return;
    }
    let face = build_positioning_face(color);
    let rotate_left = satellite_button(
        &Image::from_icon_name("object-rotate-left-symbolic"),
        &fl!(language_loader(), "seat-rotate-left"),
    );
    let rotate_center = satellite_button(
        &aim_center_icon(),
        &fl!(language_loader(), "seat-rotate-center"),
    );
    let rotate_right = satellite_button(
        &Image::from_icon_name("object-rotate-right-symbolic"),
        &fl!(language_loader(), "seat-rotate-right"),
    );
    {
        let state_left = state.clone();
        rotate_left.connect_clicked(move |_| {
            rotate_seat(&state_left, seat, |pose| {
                RotationRad::new(pose.orientation.as_f64() - ROTATE_STEP)
            });
        });
    }
    {
        let state_center = state.clone();
        rotate_center.connect_clicked(move |_| {
            rotate_seat(&state_center, seat, |pose| {
                pose.seat.anchor.rotation().to_rotation_rad()
            });
        });
    }
    {
        let state_right = state.clone();
        rotate_right.connect_clicked(move |_| {
            rotate_seat(&state_right, seat, |pose| {
                RotationRad::new(pose.orientation.as_f64() + ROTATE_STEP)
            });
        });
    }
    let _ = board.add_card_with_id(
        id,
        &face,
        CardConfig {
            title: Some(title.to_string()),
            // First frame at the board's center - the sync tick pins
            // the ring onto the seat's edge point right away.
            position: CardAnchor::Center,
            // The seat sits at the surface edge: the ring may reach
            // off-canvas outward.
            bounds_mode: BoundsMode::Loose,
            shape: CardShape::Annulus,
            content: CardContent::Cover,
            hole_ratio: Some(Fraction::new(POSITIONING_HOLE_RATIO)),
            // The whole band drags - the hole stays click-through -
            // and the two-finger rotate gesture carries the seat's
            // free orientation (no quarter-turn grip for a free
            // angle).
            draggable: true,
            rotatable: true,
            drag_handle: DragHandle::WholeCard,
            scalable: false,
            resizable: false,
            rotate_grip: false,
            foldable: false,
            closable: true,
            // Hide, not remove - the tick's wanted/hidden sets hold
            // the open intent, `Remove` would lose the memory the
            // master switch restores from.
            close_action: CardCloseAction::Hide,
            // Header bar with just title and close.
            chrome: Some(vec![
                ChromeSlot::inline(ChromeElement::Title),
                ChromeSlot::inline(ChromeElement::Close),
            ]),
            // Rotate controls anchored to a tight arc at the ring's
            // top. `KeepCardAngle` orbits the positions with the
            // card's rotation while the widgets stay screen-upright.
            satellites: Some(CardSatellites {
                layout: SatelliteLayout::Radial(RadialConfig {
                    distribution: SatelliteDistribution::Anchored,
                    ..Default::default()
                }),
                rotation_mode: SatelliteRotationMode::KeepCardAngle,
                satellites: vec![
                    SatelliteConfig::custom("rotate-left", rotate_left.upcast::<gtk4::Widget>())
                        .with_anchor(Rotation::Free(RotationRad::new(
                            SATELLITE_TOP - SATELLITE_SPREAD,
                        ))),
                    SatelliteConfig::custom(
                        "rotate-center",
                        rotate_center.upcast::<gtk4::Widget>(),
                    )
                    .with_anchor(Rotation::Free(RotationRad::new(SATELLITE_TOP))),
                    SatelliteConfig::custom("rotate-right", rotate_right.upcast::<gtk4::Widget>())
                        .with_anchor(Rotation::Free(RotationRad::new(
                            SATELLITE_TOP + SATELLITE_SPREAD,
                        ))),
                ],
                ..Default::default()
            }),
            ..Default::default()
        },
    );
}

/// Re-pins a positioning ring onto its seat: center on the seat's
/// edge point, rotation on the screen-mapped marker orientation.
/// Drift below the thresholds is ignored so a steady seat does not
/// re-notify `geometry-changed` every tick.
fn sync_positioning_card(card: &Card, center: Vec2<Pixels>, angle: RotationRad) {
    let geometry = card.geometry();
    if geometry.position.0.distance_f64(&center) > POSITIONING_DRIFT {
        card.set_position(CardPosition::new(center));
    }
    let delta = geometry.rotation.to_rotation_rad().signed_delta_to(angle);
    if delta.abs().as_f64() > POSITIONING_ROTATION_DRIFT {
        card.set_rotation(Rotation::quantized(angle));
    }
}

/// Whether a ring geometry `(x, y, angle)` drifted from another past
/// the sync thresholds - position in px, rotation as wrapped
/// radians.
fn geometry_differs(a: (f64, f64, f64), b: (f64, f64, f64)) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) > POSITIONING_DRIFT
        || RotationRad::new(a.2)
            .signed_delta_to(RotationRad::new(b.2))
            .abs()
            .as_f64()
            > POSITIONING_ROTATION_DRIFT
}

/// The seat pose a user-moved ring implies - the inverse of
/// `seat_screen_angle`/`mm_to_screen`: `SurfaceFit::unmap` walks
/// the card center back onto surface millimeters, a short probe
/// along the ring's screen angle unmaps its facing direction, and
/// [`SeatPose::from_position`] snaps both onto the nearest table
/// edge.
fn card_seat_pose(
    geometry: &CardGeometry,
    cal: Calibration,
    bounds: &Rect<Millimeters>,
    canvas: Vec2<Pixels>,
    rotation: DisplayRotation,
) -> SeatPose {
    let fit = cal.surface_fit(canvas, rotation);
    // `mm_to_screen` maps device-local mm - `unmap` returns
    // fit-local mm, so re-add the device origin it subtracted.
    let origin = Vec2::<Millimeters>::new(cal.x_min / cal.x_res, cal.y_min / cal.y_res);
    let center = fit.unmap(geometry.position.0) + origin;
    let angle = geometry.rotation.to_rotation_rad().as_f64();
    let probe = fit
        .unmap(geometry.position.0 + Vec2::<Pixels>::new(angle.cos() * 10.0, angle.sin() * 10.0))
        + origin;
    let orientation = RotationRad::new((probe.y - center.y).atan2(probe.x - center.x));
    let pose = SeatPose::from_position(center, *bounds, orientation);
    // Within `CORNER_SNAP` of a corner the seat re-anchors to it and
    // faces the 45-degree diagonal instead of the edge.
    SeatPose::new(
        pose.seat.corner_snapped(CORNER_SNAP),
        pose.corner_snapped_orientation(CORNER_SNAP),
    )
}

/// The seat's radial orientation mapped into screen space - the same
/// transform the overlay's gaze ray takes through `mm_to_screen`, so
/// the card rotation lands exactly on the drawn angle (display
/// rotation included).
fn seat_screen_angle(
    seat: &TableTopSeat,
    center_mm: Vec2<Millimeters>,
    cal: Calibration,
    canvas: Vec2<Pixels>,
    rotation: DisplayRotation,
) -> RotationRad {
    let orientation = seat.pose.orientation.as_f64();
    let center = cal.mm_to_screen(center_mm, canvas, rotation);
    let gaze = cal.mm_to_screen(
        center_mm + Vec2::<Millimeters>::new(orientation.cos(), orientation.sin()),
        canvas,
        rotation,
    );
    RotationRad::new((gaze.y - center.y).atan2(gaze.x - center.x))
}

/// The positioning ring's face: a `Cover` `DrawingArea` the annulus
/// silhouette clips to the band. The band paints in the seat's
/// marker color (neutral `Seat` slot for virtual seats); the bright
/// tick at angle 0 marks the seat's gaze-forward direction - the
/// card's rotation carries it onto the mapped orientation.
fn build_positioning_face(color: Color<f64>) -> DrawingArea {
    let face = DrawingArea::new();
    let extent = POSITIONING_DIAMETER.ceil() as i32;
    face.set_content_width(extent);
    face.set_content_height(extent);
    let outer_radius = POSITIONING_DIAMETER / 2.0;
    let inner_radius = outer_radius * POSITIONING_HOLE_RATIO;
    face.set_draw_func(move |_area, cr, _width, _height| {
        let center = POSITIONING_DIAMETER / 2.0;
        ring(cr, center, inner_radius, outer_radius);
        color.apply_alpha(cr, 0.3);
        let _ = cr.fill_preserve();
        color.apply_alpha(cr, 0.9);
        cr.set_line_width(1.5);
        let _ = cr.stroke();
        for index in 0..4 {
            let angle = index as f64 * std::f64::consts::FRAC_PI_2;
            let accent = index == 0;
            color.apply_alpha(cr, if accent { 0.9 } else { 0.4 });
            cr.set_line_width(if accent { 3.0 } else { 1.5 });
            cr.move_to(
                center + angle.cos() * (inner_radius + 4.0),
                center + angle.sin() * (inner_radius + 4.0),
            );
            cr.line_to(
                center + angle.cos() * (outer_radius - 4.0),
                center + angle.sin() * (outer_radius - 4.0),
            );
            let _ = cr.stroke();
        }
    });
    face
}

/// The crosshair icon inside the per-row positioning toggle - drawn
/// in cairo, Adwaita ships no reticle symbolic. Shared with the
/// dead-zones card's identical toggle column.
pub(crate) fn crosshair_icon() -> DrawingArea {
    let icon = DrawingArea::new();
    icon.set_content_width(16);
    icon.set_content_height(16);
    // Keep the 16 px content centered - FILL would stretch the area
    // over the whole button and leave the drawing top-left.
    icon.set_halign(Align::Center);
    icon.set_valign(Align::Center);
    icon.set_draw_func(|_area, cr, _width, _height| {
        let center = 8.0;
        let radius = 4.5;
        cr.set_source_rgba(0.92, 0.93, 0.96, 0.9);
        cr.set_line_width(1.4);
        cr.arc(center, center, radius, 0.0, 2.0 * std::f64::consts::PI);
        let _ = cr.stroke();
        for index in 0..4 {
            let angle = index as f64 * std::f64::consts::FRAC_PI_2;
            cr.move_to(
                center + angle.cos() * (radius + 1.5),
                center + angle.sin() * (radius + 1.5),
            );
            cr.line_to(
                center + angle.cos() * (radius + 3.5),
                center + angle.sin() * (radius + 3.5),
            );
            let _ = cr.stroke();
        }
    });
    icon
}

/// A positioning ring's orbit button: `round-button` styling (the
/// menu card's folded FAB shares it) around its icon, localized
/// `tooltip`.
fn satellite_button(icon: &impl IsA<gtk4::Widget>, tooltip: &str) -> Button {
    let button = Button::new();
    button.set_child(Some(icon));
    button.add_css_class("round-button");
    button.set_tooltip_text(Some(tooltip));
    button
}

/// The center satellite's icon - an arrow pointing into a circle's
/// center, "face the table center". Adwaita ships no fitting
/// symbolic, so it is drawn in cairo like `crosshair_icon`.
fn aim_center_icon() -> DrawingArea {
    let icon = DrawingArea::new();
    icon.set_content_width(16);
    icon.set_content_height(16);
    icon.set_halign(Align::Center);
    icon.set_valign(Align::Center);
    icon.set_draw_func(|_area, cr, _width, _height| {
        let center = 8.0;
        cr.set_source_rgba(0.92, 0.93, 0.96, 0.9);
        cr.set_line_width(1.4);
        // The circle the arrow aims into.
        cr.arc(center, center, 5.0, 0.0, 2.0 * std::f64::consts::PI);
        let _ = cr.stroke();
        // Arrow from the top edge to just short of the center.
        cr.move_to(center, 0.8);
        cr.line_to(center, center - 1.2);
        let _ = cr.stroke();
        cr.move_to(center - 2.2, center - 3.4);
        cr.line_to(center, center - 1.2);
        cr.line_to(center + 2.2, center - 3.4);
        let _ = cr.stroke();
    });
    icon
}

/// Sends `UpdateSeat` with the orientation `adjust` derives from
/// the seat's live pose - the satellites' rotation path into the
/// runtime (marker and name stay untouched, the bidirectional sync
/// re-pins the ring onto the result). Silent no-op while the seat
/// or the lock is gone.
fn rotate_seat(
    state: &Arc<Mutex<SharedState>>,
    seat: SeatId,
    adjust: impl Fn(&SeatPose) -> RotationRad,
) {
    let pose = {
        let Ok(s) = state.lock() else {
            return;
        };
        s.seat_sessions
            .iter()
            .flat_map(|session| session.seats.iter())
            .find(|table_seat| table_seat.id == seat)
            .map(|table_seat| SeatPose::new(table_seat.pose.seat, adjust(&table_seat.pose)))
    };
    let Some(pose) = pose else {
        return;
    };
    let (command, _ignored) =
        ControlCommand::update_seat(seat, Owner::new(GUI_SEAT_OWNER), None, None, Some(pose));
    send_command(state, command);
}
