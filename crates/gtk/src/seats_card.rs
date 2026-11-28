//! The seats card - every claimed seat session's roster (seat name,
//! owner, marker profile, table side, edge fraction, radial
//! orientation) as a movable card on the `FloatingBoard`
//! (TANGIBLE_OBJECTS_TABLE_TOP_SEAT.md).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use gtk4::Align;
use gtk4::Box as GtkBox;
use gtk4::Button;
use gtk4::Grid;
use gtk4::Label;
use gtk4::Orientation;
use gtk4::glib::ControlFlow;
use gtk4::prelude::*;
use i18n_embed_fl::fl;
use smearor_commons_geometry::Fraction;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Rect;
use smearor_commons_geometry::Vec2;
use smearor_commons_layout::Seat;
use smearor_commons_layout::SeatPose;
use smearor_commons_layout::TableSide;
use tangible_objects_model::Calibration;
use tangible_objects_model::Owner;
use tangible_objects_model::SeatId;
use tangible_objects_model::SeatMarkerState;
use tangible_objects_model::SeatName;
use tangible_objects_model::SeatSessionName;
use tangible_objects_runtime::AddSeatRequest;
use tangible_objects_runtime::ControlCommand;
use tokio::sync::oneshot;

use crate::folded_badge::count_badge;
use crate::language_loader;
use crate::shared_state::SharedState;
use crate::shared_state::send_command;
use crate::shared_state::single_touch;

/// The session the GUI claims for seats added from this card - the
/// command queue applies `ClaimSeatSession` before each `AddSeat`, so
/// the session exists (idempotent claim) even on a fresh board.
const GUI_SEAT_SESSION: &str = "gui";
/// Owner the GUI claims its seat session under.
const GUI_SEAT_OWNER: &str = "gui";

/// Widgets of one seat row - kept across ticks so only the volatile
/// cells (pose, marker state) rewrite.
struct SeatRow {
    /// The seat this row displays - the rebuild key.
    id: SeatId,
    /// Seat name cell - dimmed while the marker is absent.
    name: Label,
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
}

/// Builds the seats-card content: a `Seat name | Owner | Profile name |
/// Table side | Fraction | Rotation` grid refreshed from
/// [`SharedState`] every 100 ms. Rows rebuild only when the seat set
/// changes; the pose cells update in place. The folded-content badge
/// shows `anchored/total` seats alongside the card body; folded it is
/// a thumb-sized translucent FAB (`.badge-fab`).
pub fn create_seats_card(state: &Arc<Mutex<SharedState>>) -> (GtkBox, GtkBox) {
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
            let (Some(touch), Some(calibration)) = (single_touch(&s), s.calibration) else {
                return;
            };
            (next_seat_name(&s), seat_pose_at(&calibration, touch.pos))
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
    let state_tick = state.clone();
    let rows_tick = rows.clone();
    let grid_tick = grid.clone();
    let add_tick = add_button.clone();
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        let grid = &grid_tick;
        let s = match state_tick.lock() {
            Ok(s) => s,
            Err(_) => return ControlFlow::Continue,
        };
        add_tick.set_sensitive(single_touch(&s).is_some() && s.calibration.is_some());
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
                let name = Label::new(None);
                let owner = Label::new(None);
                let profile = Label::new(None);
                let side = Label::new(None);
                let fraction = Label::new(None);
                let rotation = Label::new(None);
                let row = index as i32 + 1;
                for (column, label) in [&name, &owner, &profile, &side, &fraction, &rotation]
                    .iter()
                    .enumerate()
                {
                    label.set_halign(Align::Start);
                    grid.attach(*label, column as i32, row, 1, 1);
                }
                rows.push(SeatRow {
                    id: seat.id,
                    name,
                    owner,
                    profile,
                    side,
                    fraction,
                    rotation,
                });
            }
        }
        for (seat, row) in seats.iter().zip(rows.iter()) {
            row.name.set_label(seat.name.as_str());
            // Absent markers dim the whole row - mirrors the seat
            // overlay's alpha reduction while the marker is lifted.
            let absent = seat.state == SeatMarkerState::Absent;
            for label in [
                &row.name,
                &row.owner,
                &row.profile,
                &row.side,
                &row.fraction,
                &row.rotation,
            ] {
                if absent {
                    label.add_css_class("dim-label");
                } else {
                    label.remove_css_class("dim-label");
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
            row.side.set_label(&match seat.pose.seat.side {
                TableSide::Bottom => fl!(language_loader(), "side-bottom"),
                TableSide::Left => fl!(language_loader(), "side-left"),
                TableSide::Top => fl!(language_loader(), "side-top"),
                TableSide::Right => fl!(language_loader(), "side-right"),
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
        }
        ControlFlow::Continue
    });

    let body = GtkBox::new(Orientation::Vertical, 6);
    body.append(&grid);
    body.append(&add_button);
    (body, badge)
}

/// The virtual seat's pose from the touch's surface position: the
/// nearest calibrated edge carries it, the touch's fraction along
/// that edge pins `offset`, and the seat faces the table's inside
/// (`TableSide`'s canonical orientation).
fn seat_pose_at(calibration: &Calibration, pos: Vec2<Millimeters>) -> SeatPose {
    let bounds = Rect::new(
        Vec2::<Millimeters>::ZERO,
        Vec2::from_mm(calibration.width_mm(), calibration.height_mm()),
    );
    let side = TableSide::nearest_edge(pos, bounds);
    let offset = match side {
        TableSide::Bottom | TableSide::Top => pos.x / calibration.width_mm().as_f64(),
        TableSide::Left | TableSide::Right => pos.y / calibration.height_mm().as_f64(),
    };
    SeatPose::new(
        Seat::at(side, Fraction::new(offset.clamp(0.0, 1.0))),
        side.to_quarter_turn().to_rotation_rad(),
    )
}

/// Next free `seat-N` name across every session's roster - the
/// session name is fixed (`gui`), the seat names count up.
fn next_seat_name(s: &SharedState) -> String {
    (1..)
        .map(|index| format!("seat-{index}"))
        .find(|name| {
            !s.seat_sessions
                .iter()
                .flat_map(|session| session.seats.iter())
                .any(|seat| seat.name.as_str() == name)
        })
        .unwrap_or_else(|| "seat-gui".to_string())
}
