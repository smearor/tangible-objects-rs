//! Touch passthrough - the Wayland `set_input_region` sync that lets
//! touches fall through to the desktop beneath except where a card or
//! a registered dead zone is hit (`SetTouchPassthrough` /
//! `--touch-passthrough`).

use cairo::RectangleInt;
use floating_board::CardGeometry;
use floating_board::FloatingBoard;
use gtk4::cairo::Region;
use gtk4::gdk::Surface;
use gtk4::glib::ControlFlow;
use gtk4::glib::timeout_add_local;
use gtk4::graphene::Point;
use gtk4::prelude::*;
use smearor_commons_geometry::Circle;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::Rect;
use smearor_commons_geometry::ScaleFactor;
use smearor_commons_geometry::Vec2;
use smearor_commons_geometry::WidgetSizeExt;
use smearor_commons_layout::View;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::Hash;
use std::hash::Hasher;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use tangible_objects_model::Calibration;
use tangible_objects_model::CardFootprint;
use tangible_objects_model::CardId;
use tangible_objects_model::DeadZone;
use tangible_objects_model::DisplayRotation;
use tangible_objects_model::FieldSet;
use tangible_objects_model::InputRegionDiagnostics;
use tracing::debug;
use tracing::warn;

use crate::shared_state::SharedState;

/// Ticks between forced region rebuilds - the board signals and the
/// state compare cannot see every rasterization input (a card's
/// natural size can drift without an allocation change), so the
/// region re-derives periodically as a safety net. ~3 s at the
/// 100 ms tick.
const FORCE_REBUILD_TICKS: u64 = 30;

/// The board-side state `cards_region` rasterizes from - camera view
/// plus every card's geometry and visibility. Compared when a board
/// signal marks the region dirty: `geometry-changed` also fires for
/// touch events that apply no transform (a jittering contact on a
/// card), so the signal alone must not trigger the rasterization.
#[derive(Debug, PartialEq)]
struct BoardSnapshot {
    /// Camera mapping workspace onto the widget (pan/zoom/rotation).
    view: View<Pixels>,
    /// `(id, geometry, visible)` per card, in `cards()` order.
    cards: Vec<(CardId, CardGeometry, bool)>,
}

/// The non-board inputs `passthrough_region` rasterizes from, compared
/// every tick - cheap `PartialEq` fields only (board-side churn arrives
/// via the `geometry-changed`/`card-*` signals instead).
#[derive(Debug, PartialEq)]
struct RegionInputs {
    /// `SetTouchPassthrough`/`--touch-passthrough` flag.
    enabled: bool,
    /// Registered dead zones rasterized into the region.
    dead_zones: Vec<DeadZone>,
    /// Registered field sets - `suppress`ed fields stay inside the
    /// region so the overlay swallows their contacts (same contract
    /// as dead zones). `passthrough`-policy sets never enter the
    /// region: their contacts belong to the app beneath the overlay,
    /// which is exactly what falling through accomplishes
    /// (FIELD_SET_PASSTHROUGH.md).
    field_sets: Vec<FieldSet>,
    /// mm→px calibration for the dead-zone circles.
    calibration: Option<Calibration>,
    /// Display rotation the mm mapping applies.
    rotation: DisplayRotation,
    /// Board allocation extent in pixels.
    board_size: Vec2<Pixels, i32>,
}

/// Wires the touch-passthrough input-region sync.
///
/// While enabled, the surface accepts input on the board's cards and
/// inside registered dead zones; every other touch falls through to
/// the desktop beneath (Wayland `set_input_region`; a no-op
/// elsewhere). Dead zones must stay inside the region so their
/// contacts are swallowed by the overlay - the engine drops them at
/// ingest, so the application below must not receive them either.
/// The rasterize + `set_input_region` path only runs when the hashed
/// inputs change (or on the periodic safety rebuild) - an idle board
/// must not burn a fullscreen rasterization plus Wayland round-trip
/// every 100 ms. Called once from `run_gui` after the `FloatingBoard`
/// exists. `last_applied` is caller-owned so the `io.smearor.Surface1`
/// backend reports the uploaded region live.
pub fn wire_passthrough(
    board: &FloatingBoard,
    state: &Arc<Mutex<SharedState>>,
    last_applied: Rc<RefCell<Option<(Region, Surface)>>>,
) {
    let board_sync = board.clone();
    let state_passthrough = state.clone();
    // Board-side change signal: card set, visibility and geometry
    // churn (layout, view, allocation) marks the region dirty so the
    // tick does not poll `cards()`/`view()` every 100 ms.
    let board_dirty = Rc::new(Cell::new(true));
    let dirty = board_dirty.clone();
    board.connect_geometry_changed(move |_| dirty.set(true));
    let dirty = board_dirty.clone();
    board.connect_card_added(move |_, _| dirty.set(true));
    let dirty = board_dirty.clone();
    board.connect_card_removed(move |_, _| dirty.set(true));
    let dirty = board_dirty.clone();
    board.connect_card_visibility_changed(move |_, _| dirty.set(true));
    let mut applied = false;
    let mut applied_surface: Option<Surface> = None;
    let mut applied_region_hash = 0u64;
    // The last region uploaded to the surface plus its surface - the
    // frame-clock repair hook re-uploads it after every paint phase:
    // `GtkWindow::size_allocate` runs `update_realized_window_properties`
    // under client decoration, which overwrites the surface input region
    // with the full window rect (resize handles), so any relayout that
    // reaches the window clobbers passthrough between rebuild ticks.
    // The cell is caller-owned - the surface contract backend reads
    // it for `ClickThroughRegion`.
    let mut repair_hooked_surface: Option<Surface> = None;
    let mut last_inputs: Option<RegionInputs> = None;
    let mut last_snapshot: Option<BoardSnapshot> = None;
    let mut last_events: (BTreeMap<String, u64>, Option<Vec2<Pixels>>) = Default::default();
    let mut diagnostics_written = false;
    let mut ticks = 0u64;
    timeout_add_local(Duration::from_millis(100), move || {
        ticks = ticks.wrapping_add(1);
        // Read the flag and the zone inputs under lock, drop it before
        // the GTK surface calls - `set_input_region` may dispatch into
        // event handlers that take `state` themselves.
        let (
            enabled,
            dead_zones,
            field_sets,
            calibration,
            rotation,
            event_counts,
            last_event_position,
        ) = state_passthrough
            .lock()
            .map(|s| {
                (
                    s.touch_passthrough,
                    s.dead_zones.clone(),
                    s.field_sets.clone(),
                    s.calibration,
                    s.rotation,
                    s.event_counts.clone(),
                    s.last_event_position,
                )
            })
            .unwrap_or_default();
        let inputs = RegionInputs {
            enabled,
            dead_zones,
            field_sets,
            calibration,
            rotation,
            board_size: board_sync.allocated_size().with_unit::<Pixels>(),
        };
        let mut rebuild =
            last_inputs.as_ref() != Some(&inputs) || ticks.is_multiple_of(FORCE_REBUILD_TICKS);
        if board_dirty.replace(false) {
            let snapshot = board_snapshot(&board_sync);
            if last_snapshot.as_ref() != Some(&snapshot) {
                last_snapshot = Some(snapshot);
                rebuild = true;
            }
        }
        if !rebuild {
            // Cheap path: only the event-probe fields of the
            // diagnostics can have changed - patch them in place.
            let events = (event_counts, last_event_position);
            if enabled && events != last_events {
                if let Ok(mut s) = state_passthrough.lock() {
                    s.input_region_diagnostics.event_counts = events.0.clone();
                    s.input_region_diagnostics.last_event_position = events.1;
                }
                last_events = events;
            }
            return ControlFlow::Continue;
        }
        // Card hit areas refresh with the region rebuild - the device
        // loop filters contacts that land on a card out of the touch
        // set (a card tap must not disturb training stability or draw
        // a surface dot).
        let footprints = card_footprints(&board_sync);
        if enabled {
            // The board must not reset the region on its next
            // allocation - the consumer owns it while passthrough runs.
            board_sync.set_input_region_managed(true);
            let mut diagnostics = InputRegionDiagnostics {
                event_counts,
                last_event_position,
                ..Default::default()
            };
            last_events = (
                diagnostics.event_counts.clone(),
                diagnostics.last_event_position,
            );
            if let Some((region, origin)) = passthrough_region(
                &board_sync,
                &inputs.dead_zones,
                &inputs.field_sets,
                calibration,
                rotation,
            ) {
                diagnostics.origin = origin;
                diagnostics.rectangles = region.num_rectangles() as usize;
                diagnostics.extents = region_extents(&region);
                diagnostics.status = region.status().err().map(|e| e.to_string());
                diagnostics.first_rectangle = first_rectangle(&region);
                let region_hash = region_hash(&region);
                if let Some(surface) = board_sync.native().and_then(|n| n.surface()) {
                    // Re-apply on content change or when the surface
                    // instance was recreated under us - an identical
                    // region re-uploaded every tick is a pure Wayland
                    // round-trip.
                    if region_hash != applied_region_hash
                        || applied_surface.as_ref() != Some(&surface)
                        || !applied
                    {
                        log_region(&region, &footprints);
                        surface.set_input_region(Some(&region));
                        applied_region_hash = region_hash;
                        applied_surface = Some(surface.clone());
                        *last_applied.borrow_mut() = Some((region.clone(), surface.clone()));
                    }
                    if repair_hooked_surface.as_ref() != Some(&surface) {
                        wire_region_repair(&surface, &last_applied);
                        repair_hooked_surface = Some(surface);
                    }
                    applied = true;
                }
            }
            diagnostics.applied = applied;
            diagnostics.cards = footprints.clone();
            if let Ok(mut s) = state_passthrough.lock() {
                s.input_region_diagnostics = diagnostics;
            }
            diagnostics_written = true;
        } else {
            if applied {
                applied = false;
                applied_region_hash = 0;
                applied_surface = None;
                repair_hooked_surface = None;
                *last_applied.borrow_mut() = None;
                board_sync.set_input_region_managed(false);
                if let Some(surface) = board_sync.native().and_then(|n| n.surface()) {
                    surface.set_input_region(None);
                }
            }
            if diagnostics_written {
                diagnostics_written = false;
                if let Ok(mut s) = state_passthrough.lock() {
                    s.input_region_diagnostics = InputRegionDiagnostics::default();
                }
            }
            last_events = Default::default();
        }
        if let Ok(mut s) = state_passthrough.lock() {
            s.card_footprints = footprints;
        }
        last_inputs = Some(inputs);
        ControlFlow::Continue
    });
}

/// The card-set state `cards_region` rasterizes from - verifies a
/// `geometry-changed`/`card-*` signal before the expensive
/// rasterization runs, since the board also emits `geometry-changed`
/// for touch events that apply no transform (a jittering contact on
/// a card).
fn board_snapshot(board: &FloatingBoard) -> BoardSnapshot {
    BoardSnapshot {
        view: board.view(),
        cards: board
            .cards()
            .iter()
            .map(|card| {
                (
                    CardId::new(card.id().to_string()),
                    card.geometry(),
                    board.is_card_visible(&card.id()).unwrap_or(false),
                )
            })
            .collect(),
    }
}

/// Per-card hit areas in board-layer pixels - every card on the
/// board with its position, rotation, scale and the rasterized
/// footprint bounds. Consumed by the input-region diagnostics and by
/// the device loop's card-touch filter, so it is collected on every
/// tick whether passthrough is enabled or not.
fn card_footprints(board: &FloatingBoard) -> Vec<CardFootprint> {
    board
        .cards()
        .iter()
        .map(|card| {
            let geometry = card.geometry();
            let footprint = card.footprint();
            let extents = region_extents(&footprint);
            let alignment = board.card_alignment(card);
            let rendered = alignment.rendered;
            let placed = alignment.placed;
            // `Card::is_visible` is the widget's own GTK flag - the
            // board hides the scaling wrapper, so ask it.
            let visible = board.is_card_visible(&card.id()).unwrap_or(false);
            let mut chain = Vec::new();
            if visible
                && let Some(drift) = alignment.drift
                && (drift.x.abs() > 1.0 || drift.y.abs() > 1.0)
            {
                chain = card.ancestor_chain();
                debug!(
                    card = %card.id(),
                    position = ?alignment.position,
                    placed = ?placed.map(|p| (p.x, p.y)),
                    rendered = ?rendered.map(|r| (r.min.x, r.min.y, r.size.x, r.size.y)),
                    drift = ?(drift.x, drift.y),
                    chain = ?chain,
                    "rendered card drifted from its model position - input region cannot cover it"
                );
            }
            debug!(
                card = %card.id(),
                position = ?geometry.position,
                rotation = ?geometry.rotation,
                scale = ?geometry.scale,
                footprint = ?extents.map(|e| (e.min.x, e.min.y, e.size.x, e.size.y)),
                visible = %visible,
                "passthrough card footprint"
            );
            let (_, natural) = card.measure_size();
            CardFootprint {
                card_id: CardId::new(card.id().to_string()),
                position: geometry.position.into(),
                rotation: geometry.rotation,
                scale: ScaleFactor::new(geometry.scale.into()),
                visible,
                footprint: extents,
                natural: natural.with_unit::<Pixels>(),
                allocated: card.allocated_size().with_unit::<Pixels>(),
                rendered,
                placed,
                chain,
                footprint_status: footprint.status().err().map(|e| e.to_string()),
                footprint_rectangles: footprint.num_rectangles() as usize,
                first_rectangle: first_rectangle(&footprint),
            }
        })
        .collect()
}

/// The passthrough input region in surface coordinates: the rotated
/// footprints of every card on the board, unioned with the rasterized
/// screen circles of all registered dead zones. Returns the region
/// plus the board-to-surface origin offset it was translated by.
fn passthrough_region(
    board: &FloatingBoard,
    dead_zones: &[DeadZone],
    field_sets: &[FieldSet],
    calibration: Option<Calibration>,
    rotation: DisplayRotation,
) -> Option<(Region, Vec2<Pixels>)> {
    let native = board.native()?;
    let region = board.cards_region();
    union_satellite_orbits(board, &region);
    union_dead_zones(&region, board, dead_zones, calibration, rotation);
    union_suppressed_fields(&region, board, field_sets, calibration, rotation);
    if region.is_empty() {
        return Some((region, Vec2::ZERO));
    }
    let origin = board.compute_point(&native, &Point::new(0.0, 0.0))?;
    region.translate(origin.x().round() as i32, origin.y().round() as i32);
    Some((
        region,
        Vec2::<Pixels>::new(f64::from(origin.x()), f64::from(origin.y())),
    ))
}

/// Re-uploads the last applied passthrough region after every frame
/// paint. `GtkWindow::size_allocate` calls
/// `update_realized_window_properties`, which resets the surface input
/// region to the window's border rect plus resize-handle padding on
/// every window-level relayout under client decoration - any card
/// `queue_allocate`/`queue_resize` bubbling to the root therefore
/// clobbers the passthrough region between rebuild ticks, and the
/// hash-skip keeps it broken. Re-applying before the surface commits
/// makes the clobber invisible to the compositor; unchanged uploads
/// are deduplicated by `gdk_surface_set_input_region`'s own
/// `cairo_region_equal` check, so an idle frame costs a region compare
/// and no Wayland round-trip.
fn wire_region_repair(surface: &Surface, last_applied: &Rc<RefCell<Option<(Region, Surface)>>>) {
    let clock = surface.frame_clock();
    // Both signals: `layout` runs after GTK's own relayout handler in
    // connect order (GTK hooked the clock when the window realized, we
    // connect later), `paint` is a phase-order backstop in case the
    // internal handler was wired after us. `wl_surface.set_input_region`
    // is pending state - the last request before the commit wins.
    let last_applied_layout = last_applied.clone();
    clock.connect_layout(move |_| reapply_region(&last_applied_layout));
    let last_applied_paint = last_applied.clone();
    clock.connect_paint(move |_| reapply_region(&last_applied_paint));
}

/// Uploads the cached passthrough region to its surface - a no-op at
/// the Wayland level when the live region already matches, because
/// `gdk_surface_set_input_region` skips equal regions internally.
fn reapply_region(last_applied: &Rc<RefCell<Option<(Region, Surface)>>>) {
    if let Some((region, surface)) = last_applied.borrow().as_ref() {
        surface.set_input_region(Some(region));
    }
}

/// Integer extents of a cairo region - `None` when the region is
/// empty. Shared by the unioned input region and every card
/// footprint in the diagnostics payload.
fn region_extents(region: &Region) -> Option<Rect<Pixels, i32>> {
    if region.is_empty() {
        return None;
    }
    let extents = RectangleInt::new(0, 0, 0, 0);
    region.extents(&extents);
    Some(Rect::from(extents))
}

/// The region's first stored rectangle - a direct coordinate probe
/// that bypasses `extents` entirely.
fn first_rectangle(region: &Region) -> Option<Rect<Pixels, i32>> {
    if region.is_empty() || region.num_rectangles() <= 0 {
        return None;
    }
    Some(Rect::from(region.rectangle(0)))
}

/// Content hash of the region's rectangle list - the change signal
/// gating `set_input_region` re-uploads. `pub(crate)` for the surface
/// contract backend's `ClickThroughRegion` poll diff.
pub(crate) fn region_hash(region: &Region) -> u64 {
    let mut hasher = DefaultHasher::new();
    for index in 0..region.num_rectangles() {
        let rect = region.rectangle(index);
        rect.x().hash(&mut hasher);
        rect.y().hash(&mut hasher);
        rect.width().hash(&mut hasher);
        rect.height().hash(&mut hasher);
    }
    hasher.finish()
}

/// Logs the full rectangle list on every applied change - the MCP
/// diagnostics only expose count/first-rect, which is not enough to
/// tell which rectangles `set_input_region` actually got. Also probes
/// `contains_point` at every visible card's footprint center so a
/// corrupted union (rectangles stored but not covering their area)
/// shows up immediately.
fn log_region(region: &Region, footprints: &[CardFootprint]) {
    let rectangles = (0..region.num_rectangles())
        .map(|index| {
            let rect = region.rectangle(index);
            format!(
                "{}+{} {}x{}",
                rect.x(),
                rect.y(),
                rect.width(),
                rect.height()
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    let extents = RectangleInt::new(0, 0, 0, 0);
    region.extents(&extents);
    let coverage = footprints
        .iter()
        .filter(|footprint| footprint.visible)
        .filter_map(|footprint| {
            footprint.footprint.as_ref().map(|rect| {
                let model = region.contains_point(rect.center().x, rect.center().y);
                let rendered = footprint
                    .rendered
                    .as_ref()
                    .map(|bounds| {
                        region.contains_point(
                            bounds.center().x.round() as i32,
                            bounds.center().y.round() as i32,
                        )
                    })
                    .map(|covered| if covered { 't' } else { 'F' })
                    .unwrap_or('?');
                format!(
                    "{}={}/{}",
                    footprint.card_id,
                    if model { 't' } else { 'F' },
                    rendered
                )
            })
        })
        .collect::<Vec<_>>()
        .join(" ");
    debug!(
        status = ?region.status(),
        extents = ?(extents.x(), extents.y(), extents.width(), extents.height()),
        %coverage,
        %rectangles,
        "passthrough input region"
    );
}

/// Cards mounting satellites on a radial orbit - `cards_region` does
/// not cover satellite widgets (they live outside the card's own
/// footprint), so each card's orbit disc is unioned here or its
/// satellite chrome stays touch-dead under passthrough. Dead-zone
/// ring cards carry a Close satellite, seat positioning rings carry
/// the rotate trio; both ids are dynamic (`RING_ID_PREFIX`,
/// `POSITIONING_ID_PREFIX`), so the pass matches by prefix.
// The ring cards are the only satellite mounts right now - keep the
// static list for fixed-id cards that mount satellites later.
const SATELLITE_CARDS: &[&str] = &[];

/// Radial satellites orbit 48 px outside the card outline
/// (`RadialConfig::radius` default); `SATELLITE_RADIUS` pads half a
/// satellite widget on top. The disc over-covers the orbit band's
/// gaps between satellites - a thin dead ring around the card.
const SATELLITE_ORBIT: f64 = 48.0;
const SATELLITE_RADIUS: f64 = 28.0;

/// Unions each satellite card's orbit disc into `region` (board
/// coordinates, same canvas as `cards_region`). The orbit radius is
/// derived from the rendered footprint extents plus the fixed orbit
/// offset - no satellite geometry API exists upstream yet.
fn union_satellite_orbits(board: &FloatingBoard, region: &Region) {
    for card in board.cards() {
        let id = card.id();
        let name = id.as_str();
        if !name.starts_with(crate::dead_zone_ring::RING_ID_PREFIX)
            && !name.starts_with(crate::seats_card::POSITIONING_ID_PREFIX)
            && !SATELLITE_CARDS.contains(&name)
        {
            continue;
        }
        if !board.is_card_visible(&id).unwrap_or(false) {
            continue;
        }
        let Some(extents) = region_extents(&card.footprint()) else {
            continue;
        };
        let center = Vec2::<Pixels>::new(
            f64::from(extents.min.x) + f64::from(extents.size.x) / 2.0,
            f64::from(extents.min.y) + f64::from(extents.size.y) / 2.0,
        );
        let card_radius = f64::from(extents.size.x.max(extents.size.y)) / 2.0;
        match Circle::new(center, card_radius + SATELLITE_ORBIT + SATELLITE_RADIUS).region() {
            Ok(orbit) => {
                if let Err(error) = region.union(&orbit) {
                    warn!(%error, card = %id, "failed to union satellite orbit region");
                }
            }
            Err(error) => warn!(%error, card = %id, "failed to rasterize satellite orbit"),
        }
    }
}

/// Unions every dead zone's screen circle into `region` (board
/// coordinates - the card layer spans the same canvas the mm→px
/// mapping draws on, so the existing board→surface translation
/// applies to both).
fn union_dead_zones(
    region: &Region,
    board: &FloatingBoard,
    dead_zones: &[DeadZone],
    calibration: Option<Calibration>,
    rotation: DisplayRotation,
) {
    let Some(calibration) = calibration else {
        return;
    };
    let canvas = Vec2::<Pixels>::new(board.width() as f64, board.height() as f64);
    if canvas.x <= 0.0 || canvas.y <= 0.0 {
        return;
    }
    for zone in dead_zones {
        let center = calibration.mm_to_screen(zone.center, canvas, rotation);
        let radius = calibration.mm_radius_to_screen(zone.center, zone.radius, canvas, rotation);
        if radius.as_f64() <= 0.0 {
            continue;
        }
        match Circle::new(center, radius.as_f64()).region() {
            Ok(zone_region) => {
                if let Err(error) = region.union(&zone_region) {
                    warn!(%error, zone = %zone.name, "failed to union dead-zone region");
                }
            }
            Err(error) => warn!(%error, zone = %zone.name, "failed to rasterize dead-zone region"),
        }
    }
}

/// Unions every `suppress`ed field's screen rect into `region` (board
/// coordinates, same canvas as `union_dead_zones`). The engine's
/// `FieldStage` drops contacts on suppressed fields, so the overlay
/// must swallow them before they fall through - identical to the
/// dead-zone contract. Sets without `suppress` are informational only
/// and keep their area click-through; `passthrough`-policy sets keep
/// it deliberately - their contacts belong to the app beneath
/// (FIELD_SET_PASSTHROUGH.md).
fn union_suppressed_fields(
    region: &Region,
    board: &FloatingBoard,
    field_sets: &[FieldSet],
    calibration: Option<Calibration>,
    rotation: DisplayRotation,
) {
    let Some(calibration) = calibration else {
        return;
    };
    let canvas = Vec2::<Pixels>::new(board.width() as f64, board.height() as f64);
    if canvas.x <= 0.0 || canvas.y <= 0.0 {
        return;
    }
    for set in field_sets.iter().filter(|set| set.suppress && set.enabled) {
        for field in &set.fields {
            let screen = crate::draw::field_screen_region(set, field);
            let top_left = calibration.mm_to_screen(
                Vec2::<Millimeters>::new(screen.x_min.as_f64(), screen.y_min.as_f64()),
                canvas,
                rotation,
            );
            let bottom_right = calibration.mm_to_screen(
                Vec2::<Millimeters>::new(screen.x_max.as_f64(), screen.y_max.as_f64()),
                canvas,
                rotation,
            );
            let rect = RectangleInt::new(
                top_left.x.min(bottom_right.x) as i32,
                top_left.y.min(bottom_right.y) as i32,
                (top_left.x - bottom_right.x).abs() as i32,
                (top_left.y - bottom_right.y).abs() as i32,
            );
            let field_region = Region::create_rectangle(&rect);
            if let Err(error) = region.union(&field_region) {
                warn!(%error, field = %field.name, "failed to union suppressed-field region");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use cairo::RectangleInt;
    use cairo::Region;
    use smearor_commons_geometry::Circle;
    use smearor_commons_geometry::Pixels;
    use smearor_commons_geometry::Vec2;

    /// Every disk point lies inside a generated strip; each strip is a
    /// 1-px row inside the circle's bounding box.
    #[test]
    fn circle_rects_cover_the_disk() {
        let center = Vec2::<Pixels>::new(100.4, 80.6);
        let radius = 30.0;
        let strips: Vec<RectangleInt> = Circle::new(center, radius)
            .region_rects()
            .into_iter()
            .map(RectangleInt::from)
            .collect();
        assert!(!strips.is_empty());
        assert!(strips.iter().all(|strip| strip.height() == 1));
        assert!(strips.iter().all(|strip| {
            strip.y() >= (center.y - radius).floor() as i32
                && strip.y() < (center.y + radius).ceil() as i32
        }));

        let mut y = center.y - radius;
        while y <= center.y + radius {
            let mut x = center.x - radius;
            while x <= center.x + radius {
                if (x - center.x).powi(2) + (y - center.y).powi(2) <= radius * radius {
                    let covered = strips.iter().any(|strip| {
                        x >= f64::from(strip.x())
                            && x < f64::from(strip.x() + strip.width())
                            && y >= f64::from(strip.y())
                            && y < f64::from(strip.y() + 1)
                    });
                    assert!(covered, "disk point ({x}, {y}) not covered");
                }
                x += 0.25;
            }
            y += 0.25;
        }
    }

    /// cairo `Region::extents` must write the union bounds back into
    /// the passed `RectangleInt` - the diagnostics rely on it.
    #[test]
    fn cairo_extents_write_back() {
        let region = Region::create();
        region
            .union_rectangle(&RectangleInt::new(10, 20, 30, 40))
            .expect("union");
        let extents = RectangleInt::new(0, 0, 0, 0);
        region.extents(&extents);
        assert_eq!(
            (extents.x(), extents.y(), extents.width(), extents.height()),
            (10, 20, 30, 40)
        );
    }

    /// A degenerate radius produces no strips instead of a phantom row.
    #[test]
    fn circle_rects_empty_for_zero_radius() {
        let circle = Circle::new(Vec2::<Pixels>::new(10.0, 10.0), 0.0);
        assert!(circle.region_rects().is_empty());
    }
}
