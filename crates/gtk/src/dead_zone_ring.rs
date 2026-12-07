//! Dead-zone ring menus - one `CardShape::Annulus` card per dead
//! zone, centered on the zone with its hole tracing the zone's
//! suppression radius. The ring band carries the zone's info (name,
//! radius), two wedge actions (`Remove`, `Save`) and two anchored
//! orbit satellites adjusting the radius in `RADIUS_STEP_MM` steps;
//! a Close satellite completes the orbit (Hide - the row toggle
//! re-opens it). A contact inside the enabled zone floods the band
//! red - the live hit indicator. Picks inside the hole fall through
//! the card's silhouette to the tabletop, so the zone itself stays
//! touch-transparent.
//!
//! The ring is display chrome, not a movable card: it is pinned to
//! the zone position every sync tick (`draggable: false`), so it
//! tracks calibration and canvas changes the way `draw.rs` does.
//!
//! Visibility is gated three ways: the visualization card's
//! `dead-zones` master switch (the synced `dead_zones_visible`
//! flag), a per-zone `wanted` set (row toggle on), and a `hidden`
//! set (row toggle off or the ring's Close satellite). The
//! `wanted`/`hidden` sets survive master cycles - the switch turns
//! all rings off and later restores exactly the previously open
//! set.

use crate::language_loader;
use crate::shared_state::SharedState;
use crate::shared_state::send_command;
use floating_board::BoundsMode;
use floating_board::CardAnchor;
use floating_board::CardCloseAction;
use floating_board::CardConfig;
use floating_board::CardContent;
use floating_board::CardId;
use floating_board::CardPosition;
use floating_board::CardSatellites;
use floating_board::CardShape;
use floating_board::ChromeElement;
use floating_board::ChromeSlot;
use floating_board::FloatingBoard;
use floating_board::RadialConfig;
use floating_board::SatelliteConfig;
use floating_board::SatelliteDistribution;
use floating_board::SatelliteLayout;
use floating_board::SatelliteRotationMode;
use gtk4::Align;
use gtk4::Button;
use gtk4::DrawingArea;
use gtk4::EventControllerMotion;
use gtk4::GestureClick;
use gtk4::Image;
use gtk4::glib::ControlFlow;
use gtk4::prelude::*;
use i18n_embed_fl::fl;
use smearor_commons_geometry::Fraction;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::Rotation;
use smearor_commons_geometry::RotationRad;
use smearor_commons_geometry::Vec2;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use tangible_objects_model::DeadZone;
use tangible_objects_model::DeadZoneName;
use tangible_objects_runtime::ControlCommand;

/// Gap between the zone's suppression radius and the ring's inner
/// edge (px) - the hole reads as "slightly larger than the zone".
const RING_GAP: f64 = 8.0;
/// Ring band width carrying the info text and wedge actions (px).
const RING_WIDTH: f64 = 46.0;
/// Angular half-width of each action wedge.
const WEDGE_HALF_SPAN: f64 = 0.62;
/// Pointer travel (px) required before a different hover item is
/// accepted - a jittering contact on a wedge boundary cannot flap
/// the highlight, a real pointer move clears this band easily.
const HOVER_HYSTERESIS: f64 = 6.0;
/// Id prefix - ring cards are `dead-zone-ring-<zone name>`.
pub(crate) const RING_ID_PREFIX: &str = "dead-zone-ring-";

/// How far the ring's center may drift from the zone's screen
/// position before it is re-pinned (px). Positions below this stay
/// untouched so a stable zone does not re-notify every tick.
const POSITION_DRIFT: f64 = 0.5;

/// Radius adjust step the ring satellites and the roster's radius
/// spin apply per click (mm).
pub(crate) const RADIUS_STEP_MM: f64 = 5.0;
/// Smallest adjustable suppression radius (mm).
pub(crate) const RADIUS_MIN_MM: f64 = 5.0;
/// Largest adjustable suppression radius (mm).
pub(crate) const RADIUS_MAX_MM: f64 = 500.0;
/// Card-local orbit angle the radius satellites cluster around -
/// the ring is not rotatable, so the anchors stay screen-fixed at
/// the ring's top.
const SATELLITE_TOP: f64 = -std::f64::consts::FRAC_PI_2;
/// Orbit spread between the two radius satellites (rad).
const SATELLITE_SPREAD: f64 = std::f64::consts::PI / 6.0;

/// Which ring wedge the pointer is over.
#[derive(Clone, Copy, PartialEq)]
enum RingItem {
    /// The `Remove` wedge - unregisters the zone.
    Remove,
    /// The `Save` wedge - persists the live dead-zone set.
    Save,
}

/// The open/hidden sets steering one ring family (`dead-zone-ring-*`,
/// `seat-positioning-*`). Shared between the ring tick, which
/// reconciles card visibility, and the roster card's per-row
/// positioning toggles. `wanted` opens a ring even while the
/// family master switch is off; `hidden` suppresses one even while
/// it is on - both survive master cycles, so toggling the switch
/// restores exactly the previously open set.
#[derive(Clone, Default)]
pub(crate) struct RingVisibility {
    /// Keys the user explicitly opened - the roster toggle's on
    /// side, or a ring shown externally (menu card).
    pub(crate) wanted: Rc<RefCell<HashSet<String>>>,
    /// Keys the user explicitly closed - the roster toggle's off
    /// side, or a ring hidden through its own Close chrome.
    pub(crate) hidden: Rc<RefCell<HashSet<String>>>,
}

/// The ring state one card was built for - a change in either
/// value means the content face no longer matches the zone and the
/// card is rebuilt.
struct RingGeometry {
    /// Screen position of the zone center the ring shares.
    center: Vec2<Pixels>,
    /// The ring's `Cover` face - queued every visible tick so the
    /// live hit indicator repaints.
    face: DrawingArea,
    /// Outer diameter of the ring = the card's bounding square.
    outer_diameter: f64,
    /// Whether the zone suppressed contacts when the ring was built
    /// - a toggle rebuilds the ring so the band dims.
    enabled: bool,
    /// Board visibility observed last tick - the edge detector for
    /// external show/hide (Close satellite, menu toggle).
    was_visible: bool,
}

/// Wires the dead-zone ring menu: every 100 ms the ring cards are
/// reconciled with [`SharedState::dead_zones`] - missing zones get a
/// ring, gone zones lose theirs, moved zones (calibration/canvas
/// changes) get re-pinned and a geometry change rebuilds the card.
/// Each ring's visibility follows
/// `(dead_zones_visible || wanted) && !hidden`; a show/hide arriving
/// from outside (Close satellite, menu toggle) folds back into the
/// `visibility` sets, which is what lets the master switch restore
/// exactly the previously open rings.
pub fn spawn_dead_zone_rings(
    board: &FloatingBoard,
    state: &Arc<Mutex<SharedState>>,
    visibility: RingVisibility,
) {
    let board_tick = board.clone();
    let state_tick = state.clone();
    let rings: Rc<RefCell<HashMap<String, RingGeometry>>> = Rc::new(RefCell::new(HashMap::new()));
    let last_signature = Rc::new(Cell::new(0u64));
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        let (zones, master, calibration, canvas, rotation, signature) = {
            let Ok(s) = state_tick.lock() else {
                return ControlFlow::Continue;
            };
            (
                s.dead_zones.clone(),
                s.dead_zones_visible,
                s.calibration,
                s.canvas_size,
                s.rotation,
                s.hot_signature(),
            )
        };
        // The ring faces' hit indicators read the live touch
        // state - repaint only while the hot signature moves.
        let live_changed = signature != last_signature.replace(signature);
        let mut rings = rings.borrow_mut();
        let mut wanted = visibility.wanted.borrow_mut();
        let mut hidden = visibility.hidden.borrow_mut();
        // Zones the calibration cannot map get no ring; without
        // calibration every ring is stale and drops out.
        let Some(cal) = calibration else {
            for name in rings.keys().cloned().collect::<Vec<_>>() {
                remove_ring(&board_tick, &name);
            }
            rings.clear();
            return ControlFlow::Continue;
        };
        let live_names: HashSet<String> = zones
            .iter()
            .map(|zone| zone.name.as_str().to_string())
            .collect();
        for name in rings.keys().cloned().collect::<Vec<_>>() {
            if !live_names.contains(&name) {
                remove_ring(&board_tick, &name);
                rings.remove(&name);
            }
        }
        // Dead memory prunes with the roster - a re-added zone starts
        // un-wanted and un-hidden.
        wanted.retain(|name| live_names.contains(name));
        hidden.retain(|name| live_names.contains(name));
        for zone in &zones {
            let center = cal.mm_to_screen(zone.center, canvas, rotation);
            let zone_radius = cal
                .mm_radius_to_screen(zone.center, zone.radius, canvas, rotation)
                .as_f64();
            let outer_diameter = 2.0 * (zone_radius + RING_GAP + RING_WIDTH);
            let name = zone.name.as_str().to_string();
            let desired = (master || wanted.contains(&name)) && !hidden.contains(&name);
            match rings.get(&name) {
                Some(existing)
                    if (existing.outer_diameter - outer_diameter).abs() < 1.0
                        && existing.enabled == zone.enabled =>
                {
                    if existing.center.distance_f64(&center) > POSITION_DRIFT {
                        if let Ok(card) = board_tick.card(&ring_id(&name)) {
                            card.set_position(CardPosition::new(center));
                        }
                        if let Some(ring) = rings.get_mut(&name) {
                            ring.center = center;
                        }
                    }
                }
                Some(existing) => {
                    let was_visible = existing.was_visible;
                    remove_ring(&board_tick, &name);
                    rings.remove(&name);
                    let face = add_ring(
                        &board_tick,
                        &state_tick,
                        zone,
                        center,
                        zone_radius,
                        outer_diameter,
                        desired,
                    );
                    rings.insert(
                        name.clone(),
                        RingGeometry {
                            center,
                            face,
                            outer_diameter,
                            enabled: zone.enabled,
                            was_visible,
                        },
                    );
                }
                None => {
                    let face = add_ring(
                        &board_tick,
                        &state_tick,
                        zone,
                        center,
                        zone_radius,
                        outer_diameter,
                        desired,
                    );
                    rings.insert(
                        name.clone(),
                        RingGeometry {
                            center,
                            face,
                            outer_diameter,
                            enabled: zone.enabled,
                            was_visible: desired,
                        },
                    );
                }
            }
            // Visibility machine: a change the sets did not cause is
            // external (Close satellite, menu toggle) and folds back
            // into wanted/hidden - that is the memory the master
            // switch restores from.
            if let (Ok(card), Some(ring)) = (board_tick.card(&ring_id(&name)), rings.get_mut(&name))
            {
                // `Card::is_visible` is the widget's own GTK flag -
                // the board hides the scaling wrapper, so ask it.
                let actual = board_tick.is_card_visible(&card.id()).unwrap_or(false);
                if actual != ring.was_visible {
                    if actual {
                        wanted.insert(name.clone());
                        hidden.remove(&name);
                    } else {
                        hidden.insert(name.clone());
                    }
                }
                let desired = (master || wanted.contains(&name)) && !hidden.contains(&name);
                if actual != desired {
                    let _ = board_tick.set_card_visible(&card.id(), desired);
                }
                ring.was_visible = board_tick.is_card_visible(&card.id()).unwrap_or(false);
                // The hit indicator reads the live touch state -
                // repaint only while it moves.
                if live_changed {
                    ring.face.queue_draw();
                }
            }
        }
        ControlFlow::Continue
    });
}

/// The card id for a zone's ring menu.
fn ring_id(name: &str) -> CardId {
    CardId::new(format!("{RING_ID_PREFIX}{name}"))
}

/// Drops a zone's ring card, tolerating a missing card.
fn remove_ring(board: &FloatingBoard, name: &str) {
    let _ = board.remove_card(&ring_id(name));
}

/// Adds one ring card for `zone`, centered on the zone's screen
/// position and visible only when `visible` - new rings start
/// hidden unless the master switch or a row toggle asked for them.
/// `CardContent::Cover` lets the face paint the whole bounding
/// box - the card's annulus silhouette clips it down to the ring
/// band, so the hole shows the tabletop through the card.
fn add_ring(
    board: &FloatingBoard,
    state: &Arc<Mutex<SharedState>>,
    zone: &DeadZone,
    center: Vec2<Pixels>,
    zone_radius: f64,
    outer_diameter: f64,
    visible: bool,
) -> DrawingArea {
    let hole_ratio = Fraction::new((zone_radius + RING_GAP) / (outer_diameter / 2.0));
    let hover: Rc<Cell<Option<RingItem>>> = Rc::new(Cell::new(None));
    let face = build_ring_face(zone, state, zone_radius, outer_diameter, hover.clone());
    // Radius adjust satellites pinned at the ring's top - the ring
    // is not rotatable, so the anchors stay screen-fixed. The Close
    // chrome satellite is unanchored and lands in an `Anchored`
    // distribution's remaining gap.
    let radius_minus = radius_button(
        &fl!(language_loader(), "dead-zone-radius-minus"),
        "list-remove-symbolic",
    );
    wire_radius_button(&radius_minus, state, &zone.name, -RADIUS_STEP_MM);
    let radius_plus = radius_button(
        &fl!(language_loader(), "dead-zone-radius-plus"),
        "list-add-symbolic",
    );
    wire_radius_button(&radius_plus, state, &zone.name, RADIUS_STEP_MM);
    let id = ring_id(zone.name.as_str());
    let _ = board.add_card_with_id(
        id.clone(),
        &face,
        CardConfig {
            title: Some(zone.name.as_str().to_string()),
            // The ring pins to the zone's center - `Explicit` resolves
            // to a center position unchanged.
            position: CardAnchor::Explicit(CardPosition::new(center)),
            // A zone near the edge keeps its ring even where the ring
            // would poke off-canvas (`Loose` is the default).
            bounds_mode: BoundsMode::Loose,
            shape: CardShape::Annulus,
            content: CardContent::Cover,
            hole_ratio: Some(hole_ratio),
            draggable: false,
            rotatable: false,
            scalable: false,
            resizable: false,
            rotate_grip: false,
            foldable: false,
            closable: true,
            // Hide, don't remove - the menu's toggle list re-opens a
            // hidden ring; `Remove` would just respawn it next tick.
            close_action: CardCloseAction::Hide,
            headerless: true,
            // The only chrome: a Close button orbiting the ring as a
            // satellite (headerless cards have no bar to mount it in).
            chrome: Some(vec![ChromeSlot::satellite(ChromeElement::Close)]),
            satellites: Some(CardSatellites {
                layout: SatelliteLayout::Radial(RadialConfig {
                    distribution: SatelliteDistribution::Anchored,
                    ..Default::default()
                }),
                rotation_mode: SatelliteRotationMode::KeepCardAngle,
                satellites: vec![
                    SatelliteConfig::custom("radius-minus", radius_minus.upcast::<gtk4::Widget>())
                        .with_anchor(Rotation::Free(RotationRad::new(
                            SATELLITE_TOP - SATELLITE_SPREAD,
                        ))),
                    SatelliteConfig::custom("radius-plus", radius_plus.upcast::<gtk4::Widget>())
                        .with_anchor(Rotation::Free(RotationRad::new(
                            SATELLITE_TOP + SATELLITE_SPREAD,
                        ))),
                ],
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    // The input controllers live on the card, not the face: for
    // `CardShape::Annulus` floating-board marks the content holder
    // `can_target = false`, so gestures on the `DrawingArea` never
    // see a pick. Controllers on the card observe every pick inside
    // its silhouette - picks in the hole target nothing and fall
    // through to the tabletop.
    let Ok(card) = board.card(&id) else {
        return face;
    };
    let _ = board.set_card_visible(&id, visible);
    let card_widget = card.upcast_ref::<gtk4::Widget>().clone();
    wire_ring_input(
        &card_widget,
        &face,
        zone,
        outer_diameter,
        zone_radius,
        hover,
        state,
    );
    face
}

/// The ring face: a `Cover` `DrawingArea` painting the translucent
/// band, the zone's name (top) and radius (bottom), and the two
/// action wedges - `Remove` on the right, `Save` on the left. A
/// disabled zone renders the whole ring dimmed.
fn build_ring_face(
    zone: &DeadZone,
    state: &Arc<Mutex<SharedState>>,
    zone_radius: f64,
    outer_diameter: f64,
    hover: Rc<Cell<Option<RingItem>>>,
) -> DrawingArea {
    let face = DrawingArea::new();
    let extent = outer_diameter.ceil() as i32;
    face.set_content_width(extent);
    face.set_content_height(extent);
    let inner_radius = zone_radius + RING_GAP;
    let outer_radius = outer_diameter / 2.0;
    let mid_radius = (inner_radius + outer_radius) / 2.0;
    let name = zone.name.as_str().to_string();
    let radius_text = format!("{:.0} mm", zone.radius.as_f64());
    let remove_text = fl!(language_loader(), "dead-zone-remove");
    let save_text = fl!(language_loader(), "dead-zone-save");
    // A disabled zone keeps its ring as a passive marker: same
    // geometry, a third of the alpha - the wedges still work so the
    // zone can be managed while paused.
    let dim = if zone.enabled { 1.0 } else { 0.35 };
    let hover_draw = hover;
    let state_draw = state.clone();
    face.set_draw_func(move |_area, cr, _width, _height| {
        let center = outer_diameter / 2.0;
        // Live hit state: an unfiltered contact inside the enabled
        // zone turns the whole band red (the old overlay's filled
        // red circle, carried onto the ring card).
        let hit = state_draw
            .lock()
            .map(|s| {
                s.dead_zones
                    .iter()
                    .find(|z| z.name.as_str() == name)
                    .is_some_and(|z| {
                        z.enabled && s.unfiltered_touches.iter().any(|t| z.contains(&t.pos))
                    })
            })
            .unwrap_or(false);
        // The band's base fill and rim: the same translucent recipe
        // as `.badge-fab` - half-alpha fill, stronger rim. A hit
        // floods the band red.
        ring(cr, center, inner_radius, outer_radius);
        if hit {
            cr.set_source_rgba(0.85, 0.22, 0.22, 0.65 * dim);
        } else {
            cr.set_source_rgba(0.16, 0.18, 0.22, 0.5 * dim);
        }
        let _ = cr.fill_preserve();
        if hit {
            cr.set_source_rgba(0.95, 0.45, 0.45, 0.9 * dim);
        } else {
            cr.set_source_rgba(0.92, 0.93, 0.96, 0.8 * dim);
        }
        cr.set_line_width(1.5);
        let _ = cr.stroke();
        // The action wedges: `Remove` centered on 0° (right), `Save`
        // on 180° (left), each `WEDGE_HALF_SPAN` wide. The hovered
        // wedge brightens.
        for (item, angle, accent) in [
            (RingItem::Remove, 0.0, (0.85, 0.35, 0.35)),
            (RingItem::Save, std::f64::consts::PI, (0.35, 0.75, 0.5)),
        ] {
            wedge(cr, center, inner_radius, outer_radius, angle);
            let hovered = hover_draw.get() == Some(item);
            let (r, g, b) = accent;
            cr.set_source_rgba(r, g, b, if hovered { 0.65 } else { 0.3 } * dim);
            let _ = cr.fill();
        }
        // Texts: name on top and radius at the bottom stay
        // horizontal; the wedge labels run tangentially - the band
        // is too narrow for horizontal captions.
        cr.set_source_rgba(0.92, 0.93, 0.96, 0.9 * dim);
        cr.select_font_face(
            "Sans",
            gtk4::cairo::FontSlant::Normal,
            gtk4::cairo::FontWeight::Normal,
        );
        centered_text(cr, &name, center, center - mid_radius, 11.0);
        centered_text(cr, &radius_text, center, center + mid_radius, 11.0);
        tangential_text(cr, &remove_text, center, 0.0, mid_radius, 11.0);
        tangential_text(
            cr,
            &save_text,
            center,
            std::f64::consts::PI,
            mid_radius,
            11.0,
        );
    });
    face
}

/// Wedge hit-testing and hover tracking on the card widget: a press
/// inside the band whose angle lands within an action's span fires
/// its command; band picks outside every wedge do nothing (the card
/// claimed them but they are neither action nor info).
fn wire_ring_input(
    card: &gtk4::Widget,
    face: &DrawingArea,
    zone: &DeadZone,
    outer_diameter: f64,
    zone_radius: f64,
    hover: Rc<Cell<Option<RingItem>>>,
    state: &Arc<Mutex<SharedState>>,
) {
    let inner_radius = zone_radius + RING_GAP;
    let outer_radius = outer_diameter / 2.0;
    let click = GestureClick::new();
    let zone_name = zone.name.clone();
    let state_click = state.clone();
    click.connect_pressed(move |_gesture, _n_press, x, y| {
        let center = outer_diameter / 2.0;
        match wedge_item(x - center, y - center, inner_radius, outer_radius) {
            Some(RingItem::Remove) => {
                send_command(
                    &state_click,
                    ControlCommand::UnregisterDeadZone {
                        name: zone_name.clone(),
                        // Session-scoped removal - the store
                        // file survives until a Save commits it.
                        unpersist: false,
                    },
                );
            }
            Some(RingItem::Save) => {
                send_command(&state_click, ControlCommand::PersistDeadZones);
            }
            None => {}
        }
    });
    card.add_controller(click);
    // Hover highlight on the action wedges. The accepted item
    // latches at the position where it was last taken - a jittering
    // contact straddling a wedge boundary (a dead-zone ghost living
    // under its own ring) cannot flap the highlight back and forth;
    // a real pointer move clears the HOVER_HYSTERESIS band easily.
    let motion = EventControllerMotion::new();
    let face_motion = face.clone();
    let hover_motion = hover.clone();
    let hover_position = Rc::new(Cell::new((0.0f64, 0.0f64)));
    motion.connect_motion(move |_motion, x, y| {
        let center = outer_diameter / 2.0;
        let item = wedge_item(x - center, y - center, inner_radius, outer_radius);
        if item == hover_motion.get() {
            return;
        }
        let (last_x, last_y) = hover_position.get();
        if (x - last_x).hypot(y - last_y) < HOVER_HYSTERESIS {
            return;
        }
        hover_position.set((x, y));
        hover_motion.set(item);
        face_motion.queue_draw();
    });
    motion.connect_leave({
        let face_leave = face.clone();
        move |_| {
            if hover.take().is_some() {
                face_leave.queue_draw();
            }
        }
    });
    card.add_controller(motion);
}

/// The ring band path (outer circle minus the hole).
pub(crate) fn ring(cr: &gtk4::cairo::Context, center: f64, inner_radius: f64, outer_radius: f64) {
    cr.arc(
        center,
        center,
        outer_radius,
        0.0,
        2.0 * std::f64::consts::PI,
    );
    cr.new_sub_path();
    cr.arc(
        center,
        center,
        inner_radius,
        0.0,
        2.0 * std::f64::consts::PI,
    );
    cr.set_fill_rule(gtk4::cairo::FillRule::EvenOdd);
}

/// One action wedge: a sector of the band spanning
/// `WEDGE_HALF_SPAN` around `angle`.
fn wedge(cr: &gtk4::cairo::Context, center: f64, inner_radius: f64, outer_radius: f64, angle: f64) {
    cr.arc(
        center,
        center,
        outer_radius,
        angle - WEDGE_HALF_SPAN,
        angle + WEDGE_HALF_SPAN,
    );
    cr.arc_negative(
        center,
        center,
        inner_radius,
        angle + WEDGE_HALF_SPAN,
        angle - WEDGE_HALF_SPAN,
    );
    cr.close_path();
    cr.set_fill_rule(gtk4::cairo::FillRule::Winding);
}

/// Draws `text` centered on `(x, y)` in `font_size`.
fn centered_text(cr: &gtk4::cairo::Context, text: &str, x: f64, y: f64, font_size: f64) {
    cr.set_font_size(font_size);
    if let Ok(extents) = cr.text_extents(text) {
        cr.move_to(x - extents.width() / 2.0, y + extents.height() / 4.0);
        let _ = cr.show_text(text);
    }
}

/// Draws `text` centered on the ring point at `angle`/`radius`,
/// running tangentially along the band: rotate `angle - π/2` so the
/// right wedge reads bottom-to-top and the left top-to-bottom (head
/// of the text always points away from the screen's bottom edge).
fn tangential_text(
    cr: &gtk4::cairo::Context,
    text: &str,
    center: f64,
    angle: f64,
    radius: f64,
    font_size: f64,
) {
    cr.set_font_size(font_size);
    let Ok(extents) = cr.text_extents(text) else {
        return;
    };
    let _ = cr.save();
    cr.translate(center + angle.cos() * radius, center + angle.sin() * radius);
    cr.rotate(angle - std::f64::consts::FRAC_PI_2);
    cr.move_to(-extents.width() / 2.0, extents.height() / 4.0);
    let _ = cr.show_text(text);
    let _ = cr.restore();
}

/// Maps a pointer offset from the ring's center to its wedge:
/// `Remove` spans `±WEDGE_HALF_SPAN` around 0°, `Save` around π;
/// anything outside the band is `None`.
fn wedge_item(dx: f64, dy: f64, inner_radius: f64, outer_radius: f64) -> Option<RingItem> {
    let radius = dx.hypot(dy);
    if radius < inner_radius || radius > outer_radius {
        return None;
    }
    let mut angle = dy.atan2(dx);
    if angle < -std::f64::consts::PI {
        angle += 2.0 * std::f64::consts::PI;
    }
    if angle.abs() <= WEDGE_HALF_SPAN {
        Some(RingItem::Remove)
    } else if (angle.abs() - std::f64::consts::PI).abs() <= WEDGE_HALF_SPAN {
        Some(RingItem::Save)
    } else {
        None
    }
}

/// A ring satellite's round icon button.
fn radius_button(tooltip: &str, icon_name: &str) -> Button {
    let button = Button::new();
    button.set_child(Some(&Image::from_icon_name(icon_name)));
    button.add_css_class("round-button");
    button.set_halign(Align::Center);
    button.set_valign(Align::Center);
    button.set_tooltip_text(Some(tooltip));
    button
}

/// Arms a radius-step satellite: reads the live zone radius and sends
/// `SetDeadZoneRadius` clamped to the adjust bounds. `try_lock` -
/// a press landing inside the 100 ms tick's lock window drops like
/// the other control handlers.
fn wire_radius_button(
    button: &Button,
    state: &Arc<Mutex<SharedState>>,
    name: &DeadZoneName,
    delta: f64,
) {
    let name = name.clone();
    let state_click = state.clone();
    button.connect_clicked(move |_| {
        let Ok(s) = state_click.try_lock() else {
            return;
        };
        let Some(zone) = s.dead_zones.iter().find(|zone| zone.name == name) else {
            return;
        };
        let radius =
            Millimeters::new((zone.radius.as_f64() + delta).clamp(RADIUS_MIN_MM, RADIUS_MAX_MM));
        if let Some(handle) = &s.command_handle {
            handle
                .try_send_command(ControlCommand::SetDeadZoneRadius {
                    name: name.clone(),
                    radius,
                })
                .ok();
        }
    });
}
