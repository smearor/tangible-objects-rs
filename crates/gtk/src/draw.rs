//! Cairo drawing - the surface scene per mode (live figures /
//! training capture) plus the frame chrome.

use cairo::FontSlant;
use cairo::FontWeight;
use cairo::LineCap;
use i18n_embed_fl::fl;
use smearor_commons_color::Alpha;
use smearor_commons_color::Color;
use smearor_commons_drawing::Badge;
use smearor_commons_drawing::CairoTarget;
use smearor_commons_drawing::DrawIndicatorOps;
use smearor_commons_geometry::Circle;
use smearor_commons_geometry::Fraction;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::Rect;
use smearor_commons_geometry::RotationRad;
use smearor_commons_geometry::Size;
use smearor_commons_geometry::Vec2;
use smearor_commons_layout::Seat;
use smearor_commons_layout::TableAnchor;
use smearor_commons_layout::TableSide;
use std::collections::HashMap;
use std::collections::HashSet;
use std::f64::consts::FRAC_PI_2;
use std::f64::consts::PI;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;
use tangible_objects_engine::FieldCellStats;
use tangible_objects_model::Calibration;
use tangible_objects_model::CircleShape;
use tangible_objects_model::DisplayRotation;
use tangible_objects_model::Field;
use tangible_objects_model::FieldSet;
use tangible_objects_model::PatternId;
use tangible_objects_model::PatternMatch;
use tangible_objects_model::PhysicalShape;
use tangible_objects_model::PolygonShape;
use tangible_objects_model::REFERENCE_EXTENT_MM;
use tangible_objects_model::Region;
use tangible_objects_model::Shape;
use tangible_objects_model::Spell;
use tangible_objects_model::SpellArming;
use tangible_objects_model::SpellCandidate;
use tangible_objects_model::SpellDiagnostics;
use tangible_objects_model::SpellMatched;
use tangible_objects_model::StrokePolyline;
use tangible_objects_model::TangibleRenderMode;
use tangible_objects_model::TouchSet;
use tangible_objects_model::TrackedSet;

use crate::evdev_thread::STABLE_THRESHOLD;
use crate::gui_mode::GuiMode;
use crate::language_loader;
use crate::pattern_style::PatternStyle;
use crate::scene_palette::FIGURE_ACCENTS;
use crate::scene_palette::SceneColor;
use crate::shared_state::FIELD_GLOW_MS;
use crate::shared_state::SharedState;

/// Per-figure accent color - stable hash over the pattern ID.
pub(crate) fn figure_color(id: PatternId) -> Color<f64> {
    FIGURE_ACCENTS[id.as_u32() as usize % FIGURE_ACCENTS.len()]
}

/// Screen position of the `idx`-th contact - `None` when the index
/// falls outside the touch list. Match indices reference the engine
/// frame's own list; a desync between `s.touches` and `s.matches`
/// must never panic inside the GTK draw callback.
fn match_pos(
    touches: TouchSet<'_>,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
    idx: usize,
) -> Option<Vec2<Pixels>> {
    touches.as_slice().get(idx).map(|t| to_screen(&t.pos))
}

/// Draws the full frame: background, overlays, mode scene.
pub fn draw_scene(cr: &cairo::Context, size: Size<i32>, state: &Arc<Mutex<SharedState>>) {
    let canvas = size.with_unit::<Pixels>().to_f64();

    let mut s = match state.lock() {
        Ok(s) => s,
        Err(_) => return,
    };
    s.canvas_size = canvas;

    // The canvas background is the drawing area's own CSS
    // `background-color` (`.surface-bg`, alpha via `BackgroundAlpha`)
    // - a cairo fill would sit *above* that layer as an opaque cover,
    // so nothing is painted here; the widget stays transparent and the
    // desktop shows through below 100% alpha.

    // Show device error.
    if let Some(err) = &s.device_error {
        SceneColor::Error.color().apply(cr);
        cr.set_font_size(24.0);
        cr.move_to(20.0, 40.0);
        let _ = cr.show_text(err);
        return;
    }

    // User-facing message pushed via an interface (ShowMessage).
    if let Some(msg) = &s.message {
        SceneColor::Message.color().apply(cr);
        cr.set_font_size(42.0);
        if let Ok(ext) = cr.text_extents(msg) {
            cr.move_to((canvas.x - ext.width()) / 2.0, 64.0);
        } else {
            cr.move_to(20.0, 64.0);
        }
        let _ = cr.show_text(msg);
    }

    let cal = match s.calibration {
        Some(c) => c,
        None => {
            SceneColor::Notice.color().apply(cr);
            cr.set_font_size(20.0);
            cr.move_to(20.0, 40.0);
            let _ = cr.show_text(&fl!(language_loader(), "no-calibration"));
            return;
        }
    };

    let mode = s.mode;
    let touches = &s.touches;
    let matches = &s.matches;

    // Map touch points from mm to screen pixels.
    let rotation = s.rotation;
    let to_screen =
        |pos: &Vec2<Millimeters>| -> Vec2<Pixels> { cal.mm_to_screen(*pos, canvas, rotation) };
    let to_radius = |pos: Vec2<Millimeters>, radius: Millimeters| -> Pixels {
        cal.mm_radius_to_screen(pos, radius, canvas, rotation)
    };

    if s.spells_visible {
        draw_spells(
            cr,
            &s.trajectories,
            s.last_spell.as_ref(),
            s.spell_diagnostics.as_ref(),
            &s.spell_candidates,
            &s.spells,
            &to_screen,
        );
    }
    if !s.spell_markers.is_empty() {
        draw_spell_markers(cr, &s.spells, &s.spell_markers, &cal, canvas, &to_screen);
    }
    if s.edge_margin_visible {
        draw_edge_margin(cr, s.edge_margin, &cal, &to_screen);
    }
    // Field sets draw on the dead-zone formula: the master switch
    // or the row's Pos toggle opens them, an explicit Pos-off hides
    // them even under the master.
    let visible_field_sets: Vec<&FieldSet> = s
        .field_sets
        .iter()
        .filter(|set| {
            (s.fields_visible || s.field_set_wanted.contains(set.name.as_str()))
                && !s.field_set_hidden.contains(set.name.as_str())
        })
        .collect();
    if !visible_field_sets.is_empty() {
        draw_fields(
            cr,
            &visible_field_sets,
            &s.field_cells,
            &to_screen,
            &to_radius,
        );
    }
    if s.grid_visible {
        draw_grid(cr, &cal, &to_screen);
    }
    if mode == GuiMode::Training {
        draw_training(cr, touches.into(), &to_screen, &s);
    } else {
        draw_live(
            cr,
            touches.into(),
            matches,
            (&s.tracked).into(),
            &LiveStyle {
                styles: &s.pattern_styles,
                profile_bounds: s.profile_bounds_visible,
                render_mode: s.render_mode,
                vertices: s.vertices_visible,
                rotation_marker: s.rotation_marker_visible,
                canvas,
            },
            &to_screen,
            &to_radius,
        );
    }

    if s.positions_visible {
        draw_positions(
            cr,
            touches.into(),
            matches,
            (&s.tracked).into(),
            &s.field_sets,
            canvas,
            &to_screen,
        );
    }
    if s.ruler_visible {
        draw_ruler(cr, canvas, &cal, &to_screen, rotation);
    }
}

/// Spell-gesture overlay (SPELLS.md): live finger trajectories as
/// fading polylines plus a flash of the matched spell's name at the
/// gesture centroid - the debug view for the recognition pipeline.
fn draw_spells(
    cr: &cairo::Context,
    trajectories: &[Vec<Vec2<Millimeters>>],
    last_spell: Option<&(SpellMatched, Instant)>,
    diagnostics: Option<&SpellDiagnostics>,
    candidates: &[SpellCandidate],
    spells: &[Spell],
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
) {
    // Candidate corridors: per live stroke only the single best-
    // matching template among all spells still in the race -
    // drawing every candidate's band on the same anchor collapses
    // into overlapping noise. The label names the spell whose
    // channel is drawn; the "in race" readout lists the rest.
    let reference = Millimeters::new(REFERENCE_EXTENT_MM);
    for trajectory in trajectories {
        let best = candidates
            .iter()
            .filter_map(|candidate| spells.iter().find(|spell| spell.name == candidate.name))
            .flat_map(|spell| {
                spell
                    .strokes
                    .iter()
                    .enumerate()
                    .map(move |(index, template)| (spell, index, template))
            })
            .map(|(spell, index, template)| {
                let live = StrokePolyline::new(trajectory.clone())
                    .resampled()
                    .normalized(reference, spell.scale_invariant);
                let normalized = template
                    .resampled()
                    .normalized(reference, spell.scale_invariant);
                (live.prefix_frechet(&normalized), spell, index, template)
            })
            .min_by(|(a, ..), (b, ..)| a.as_f64().total_cmp(&b.as_f64()));
        if let Some((_, spell, index, _)) = best {
            draw_spell_corridor(cr, spell, index, trajectory, to_screen);
        }
    }

    // Live trajectories: cyan-ish strokes, newest points brightest.
    for (ti, traj) in trajectories.iter().enumerate() {
        let color = figure_color((ti as u32).into());
        cr.set_line_width(3.0);
        cr.set_line_cap(cairo::LineCap::Round);
        for window in traj.windows(2) {
            let a = to_screen(&window[0]);
            let b = to_screen(&window[1]);
            color.apply_alpha(cr, 0.7);
            cr.move_to(a.x, a.y);
            cr.line_to(b.x, b.y);
            let _ = cr.stroke();
        }
        // Head marker.
        if let Some(last) = traj.last() {
            let p = to_screen(last);
            color.apply_alpha(cr, 0.9);
            cr.arc(p.x, p.y, 6.0, 0.0, 2.0 * std::f64::consts::PI);
            let _ = cr.fill();
        }
    }

    // Match diagnostics stay up while the overlay is on - a near
    // miss is exactly what the debug view is for, so they precede
    // the flash's early exits.
    draw_spell_diagnostics(cr, diagnostics);

    // "In race" readout: the spells still matching the live
    // episode (enabled, armed, finger-compatible) with their
    // corridors, below the diagnostics block.
    if !candidates.is_empty() {
        let diag_rows = diagnostics.map(|diag| diag.strokes.len()).unwrap_or(0);
        let names = candidates
            .iter()
            .map(|candidate| {
                format!(
                    "{} ({:.0} mm)",
                    candidate.name.as_str(),
                    candidate.corridor.as_f64()
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        SceneColor::SpellLabel.color().apply_alpha(cr, 0.9);
        cr.set_font_size(14.0);
        cr.move_to(20.0, 136.0 + diag_rows as f64 * 20.0);
        let _ = cr.show_text(&fl!(language_loader(), "spell-in-race", names = names));
    }

    // Match flash: spell name at the gesture centroid, fading out
    // over ~1.5 s.
    let Some((matched, at)) = last_spell else {
        return;
    };
    let age = at.elapsed().as_secs_f64();
    let alpha = Alpha::new(1.5 - age);
    if alpha.is_transparent() {
        return;
    }
    let center = to_screen(&matched.center);
    SceneColor::White.color().apply_alpha(cr, alpha * 0.25);
    cr.arc(
        center.x,
        center.y,
        60.0 + age * 40.0,
        0.0,
        2.0 * std::f64::consts::PI,
    );
    let _ = cr.stroke();
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(36.0);
    SceneColor::White.color().apply_alpha(cr, alpha);
    if let Ok(ext) = cr.text_extents(matched.name.as_str()) {
        cr.move_to(center.x - ext.width() / 2.0, center.y);
        let _ = cr.show_text(matched.name.as_str());
    }
}

/// Corridor band of one template stroke around the live trajectory
/// it pairs with: the template's normalized shape mapped back into
/// the live stroke's coordinate frame (matcher's transform, inver-
/// ted), then both corridor walls as dashed offsets at ±corridor
/// in the stroke's accent color. With `scale_invariant` the band
/// breathes while the stroke grows - it pictures exactly the
/// normalized space `live_viable` measures in.
fn draw_spell_corridor(
    cr: &cairo::Context,
    spell: &Spell,
    index: usize,
    trajectory: &[Vec2<Millimeters>],
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
) {
    let (Some(first), Some(template)) = (trajectory.first(), spell.strokes.get(index)) else {
        return;
    };
    let corridor = spell.corridor;
    let scale_invariant = spell.scale_invariant;
    let name = spell.name.as_str();
    let reference = Millimeters::new(REFERENCE_EXTENT_MM);
    // Map normalized coordinates back into the live frame. The
    // extent of a still-growing stroke is small - skip degenerate
    // scales instead of collapsing the band into a point.
    let extent = trajectory
        .iter()
        .map(|point| point.distance(first).as_f64())
        .fold(0.0_f64, f64::max);
    let factor = if scale_invariant {
        if extent < 1.0 {
            return;
        }
        extent / reference.as_f64()
    } else {
        1.0
    };
    let normalized = template.resampled().normalized(reference, scale_invariant);
    let mapped: Vec<Vec2<Millimeters>> = normalized
        .points
        .iter()
        .map(|point| {
            Vec2::<Millimeters>::new(point.x * factor + first.x, point.y * factor + first.y)
        })
        .collect();
    let half = corridor.as_f64() * factor;
    let color = figure_color((index as u32).into());
    cr.set_line_cap(LineCap::Round);
    // Corridor walls: one dashed polyline per side, offset along
    // the per-vertex normals.
    cr.set_dash(&[8.0, 5.0], 0.0);
    cr.set_line_width(1.5);
    for side in [-1.0_f64, 1.0] {
        color.apply_alpha(cr, 0.55);
        let mut started = false;
        for point in corridor_side(&mapped, half * side) {
            let p = to_screen(&point);
            if started {
                cr.line_to(p.x, p.y);
            } else {
                cr.move_to(p.x, p.y);
                started = true;
            }
        }
        let _ = cr.stroke();
    }
    cr.set_dash(&[], 0.0);
    // The mapped template itself - faint, so the band reads as its
    // tolerance channel, not a second gesture.
    color.apply_alpha(cr, 0.35);
    cr.set_line_width(2.0);
    let mut started = false;
    for point in &mapped {
        let p = to_screen(point);
        if started {
            cr.line_to(p.x, p.y);
        } else {
            cr.move_to(p.x, p.y);
            started = true;
        }
    }
    let _ = cr.stroke();
    // Spell name at the corridor's start - identifies which
    // candidate this channel belongs to when several fingers run.
    if let Some(first) = mapped.first() {
        let p = to_screen(first);
        color.apply_alpha(cr, 0.85);
        cr.set_font_size(13.0);
        cr.move_to(p.x + 8.0, p.y - 8.0);
        let _ = cr.show_text(name);
    }
}

/// Parallel offset of a polyline by `distance` millimeters along
/// per-vertex normals (segment-direction average). `distance`
/// sign picks the side.
fn corridor_side(points: &[Vec2<Millimeters>], distance: f64) -> Vec<Vec2<Millimeters>> {
    let n = points.len();
    points
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let prev = points[index.saturating_sub(1)];
            let next = points[(index + 1).min(n - 1)];
            let dx = next.x - prev.x;
            let dy = next.y - prev.y;
            let length = dx.hypot(dy);
            if length < 1e-9 {
                *point
            } else {
                Vec2::<Millimeters>::new(
                    point.x - dy / length * distance,
                    point.y + dx / length * distance,
                )
            }
        })
        .collect()
}

/// Spell positioning markers (spells card's per-row crosshair
/// toggle): sketches a marked spell's arming region and template
/// strokes on the surface - the gesture's bounding box anchors at
/// the arming region's center when the trigger carries one, else at
/// the calibrated surface's center.
fn draw_spell_markers(
    cr: &cairo::Context,
    spells: &[Spell],
    marked: &std::collections::HashSet<String>,
    cal: &Calibration,
    canvas: Vec2<Pixels>,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
) {
    let color = SceneColor::Spell.color();
    for spell in spells
        .iter()
        .filter(|spell| marked.contains(spell.name.as_str()))
    {
        // Arming region when the trigger carries one (exclusive zone /
        // start spot); a dashed outline like the field overlay.
        let region = match &spell.arming {
            SpellArming::ExclusiveZone { region } | SpellArming::StartSpot { region } => {
                Some(*region)
            }
            _ => None,
        };
        if let Some(region) = region {
            let tl = to_screen(&Vec2::<Millimeters>::new(
                region.x_min.as_f64(),
                region.y_min.as_f64(),
            ));
            let br = to_screen(&Vec2::<Millimeters>::new(
                region.x_max.as_f64(),
                region.y_max.as_f64(),
            ));
            color.apply_alpha(cr, 0.08);
            cr.rectangle(tl.x, tl.y, br.x - tl.x, br.y - tl.y);
            let _ = cr.fill();
            cr.set_dash(&[6.0, 4.0], 0.0);
            cr.set_line_width(1.5);
            color.apply_alpha(cr, 0.6);
            cr.rectangle(tl.x, tl.y, br.x - tl.x, br.y - tl.y);
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);
        }

        // Template strokes: center the gesture's bounding box on the
        // arming region's center (or the surface center when the
        // spell arms without a region).
        let mut min = Vec2::<Millimeters>::new(f64::MAX, f64::MAX);
        let mut max = Vec2::<Millimeters>::new(f64::MIN, f64::MIN);
        for point in spell.strokes.iter().flat_map(|stroke| stroke.points.iter()) {
            min.x = min.x.min(point.x);
            min.y = min.y.min(point.y);
            max.x = max.x.max(point.x);
            max.y = max.y.max(point.y);
        }
        if min.x > max.x {
            continue;
        }
        let anchor = match region {
            Some(region) => Vec2::<Millimeters>::new(
                (region.x_min.as_f64() + region.x_max.as_f64()) / 2.0,
                (region.y_min.as_f64() + region.y_max.as_f64()) / 2.0,
            ),
            None => {
                let surface = cal.surface_region();
                Vec2::<Millimeters>::new(
                    (surface.x_min.as_f64() + surface.x_max.as_f64()) / 2.0,
                    (surface.y_min.as_f64() + surface.y_max.as_f64()) / 2.0,
                )
            }
        };
        let offset = Vec2::<Millimeters>::new(
            anchor.x - (min.x + max.x) / 2.0,
            anchor.y - (min.y + max.y) / 2.0,
        );
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_width(3.0);
        let mut stroke_starts: Vec<Vec2<Pixels>> = Vec::new();
        let mut stroke_ends: Vec<Vec2<Pixels>> = Vec::new();
        for (index, stroke) in spell.strokes.iter().enumerate() {
            // One accent per finger stroke - the same `figure_color`
            // vocabulary the row's finger dots use.
            let stroke_color = figure_color((index as u32).into());
            let mapped: Vec<Vec2<Millimeters>> = stroke
                .points
                .iter()
                .map(|point| Vec2::<Millimeters>::new(point.x + offset.x, point.y + offset.y))
                .collect();
            // Corridor band: the match tolerance around the stroke -
            // a faint fill between the offset walls plus a dashed
            // line per side, all in the stroke's accent. The
            // corridor is measured in normalized space; scale it by
            // the raw template's extent like `live_viable` does.
            let raw_extent = stroke
                .points
                .first()
                .map(|first| {
                    stroke
                        .points
                        .iter()
                        .map(|point| point.distance(first).as_f64())
                        .fold(0.0_f64, f64::max)
                })
                .unwrap_or(0.0);
            let half = if spell.scale_invariant && raw_extent > 1.0 {
                spell.corridor.as_f64() * raw_extent / REFERENCE_EXTENT_MM
            } else {
                spell.corridor.as_f64()
            };
            let left = corridor_side(&mapped, half);
            let right = corridor_side(&mapped, -half);
            stroke_color.apply_alpha(cr, 0.05);
            if let Some(first) = left.first() {
                let p = to_screen(first);
                cr.move_to(p.x, p.y);
                for point in left.iter().skip(1) {
                    let p = to_screen(point);
                    cr.line_to(p.x, p.y);
                }
                for point in right.iter().rev() {
                    let p = to_screen(point);
                    cr.line_to(p.x, p.y);
                }
                cr.close_path();
                let _ = cr.fill();
            }
            cr.set_dash(&[6.0, 4.0], 0.0);
            cr.set_line_width(1.5);
            for side in [&left, &right] {
                stroke_color.apply_alpha(cr, 0.2);
                let mut started = false;
                for point in side.iter() {
                    let p = to_screen(point);
                    if started {
                        cr.line_to(p.x, p.y);
                    } else {
                        cr.move_to(p.x, p.y);
                        started = true;
                    }
                }
                let _ = cr.stroke();
            }
            cr.set_dash(&[], 0.0);
            cr.set_line_width(3.0);
            for window in mapped.windows(2) {
                let a = to_screen(&window[0]);
                let b = to_screen(&window[1]);
                stroke_color.apply_alpha(cr, 0.5);
                cr.move_to(a.x, a.y);
                cr.line_to(b.x, b.y);
                let _ = cr.stroke();
            }
            // Per-finger markers: a numbered badge disc where the
            // stroke begins, a filled dot where it ends, and the
            // spell name along the stroke's middle.
            if let (Some(first), Some(last)) = (mapped.first(), mapped.last()) {
                let start = to_screen(first);
                let end = to_screen(last);
                stroke_starts.push(start);
                stroke_ends.push(end);
                let badge_text = format!("{}", index + 1);
                let mut target = CairoTarget::new(cr, Size::new(canvas.x as u32, canvas.y as u32));
                let _ = target.draw_badge(Badge::new(
                    Circle::new(Vec2::<Pixels>::new(start.x, start.y), 9.0),
                    &badge_text,
                    stroke_color,
                    Color::<f64>::new(1.0, 1.0, 1.0),
                ));
                let gray = SceneColor::Label.color();
                gray.apply_alpha(cr, 0.5);
                cr.set_line_width(1.5);
                cr.arc(end.x, end.y, 3.5, 0.0, 2.0 * std::f64::consts::PI);
                let _ = cr.fill();
                if let Some(middle) = mapped.get(mapped.len() / 2) {
                    let mid = to_screen(middle);
                    stroke_color.apply_alpha(cr, 0.9);
                    cr.set_font_size(12.0);
                    cr.move_to(mid.x + 6.0, mid.y + 14.0);
                    let _ = cr.show_text(spell.name.as_str());
                }
            }
        }
        // Finger-point connectors: a gray line through every
        // stroke's start point labelled "Start", and one through
        // every end point labelled "End" - the multi-finger
        // constellation at gesture begin and finish.
        let gray = SceneColor::Label.color();
        for (points, text, dy) in [
            (
                &stroke_starts,
                fl!(language_loader(), "spell-marker-start"),
                18.0,
            ),
            (
                &stroke_ends,
                fl!(language_loader(), "spell-marker-end"),
                -14.0,
            ),
        ] {
            let Some(first) = points.first() else {
                continue;
            };
            if points.len() > 1 {
                gray.apply_alpha(cr, 0.5);
                cr.set_line_width(1.5);
                cr.move_to(first.x, first.y);
                for point in points.iter().skip(1) {
                    cr.line_to(point.x, point.y);
                }
                let _ = cr.stroke();
            }
            cr.set_font_size(12.0);
            gray.apply_alpha(cr, 0.9);
            cr.move_to(first.x - 6.0, first.y + dy);
            let _ = cr.show_text(&text);
        }
    }
}

/// Match-evaluation readout (SPELLS.md's debug view): the last
/// evaluated spell, its score vs corridor verdict and the winning
/// assignment's per-stroke deviations. Top-left block - kept after
/// the episode ends so a near-miss stays inspectable.
fn draw_spell_diagnostics(cr: &cairo::Context, diagnostics: Option<&SpellDiagnostics>) {
    let Some(diag) = diagnostics else {
        return;
    };
    let verdict_color = if diag.matched {
        SceneColor::TouchStable.color()
    } else {
        SceneColor::TouchUnstable.color()
    };
    cr.set_font_size(16.0);
    let verdict = if diag.matched {
        "matched".to_string()
    } else if !diag.constellation_ok {
        "miss (constellation)".to_string()
    } else {
        "miss".to_string()
    };
    let header = format!(
        "spell \"{}\"  {:.1} / {:.1} mm  {}",
        diag.name.as_str(),
        diag.score.as_f64(),
        diag.corridor.as_f64(),
        verdict
    );
    verdict_color.apply_alpha(cr, 0.9);
    cr.move_to(20.0, 116.0);
    let _ = cr.show_text(&header);
    cr.set_font_size(14.0);
    for (index, stroke) in diag.strokes.iter().enumerate() {
        let line = format!(
            "stroke {} -> template {}   {:.1} mm",
            index,
            stroke.template,
            stroke.score.as_f64()
        );
        cr.move_to(20.0, 116.0 + (index + 1) as f64 * 20.0);
        let _ = cr.show_text(&line);
    }
}

/// Edge-margin overlay: semi-transparent bands and a dashed inner
/// border marking the strip where contacts are ingest-filtered.
fn draw_edge_margin(
    cr: &cairo::Context,
    margin: Millimeters,
    cal: &Calibration,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
) {
    let m = margin.as_f64();
    if m <= 0.0 {
        return;
    }
    let w_mm = cal.width_mm().as_f64();
    let h_mm = cal.height_mm().as_f64();
    let origin = to_screen(&Vec2::<Millimeters>::new(0.0, 0.0));
    let extent = to_screen(&Vec2::<Millimeters>::new(w_mm, h_mm));
    let inner_tl = to_screen(&Vec2::<Millimeters>::new(m, m));
    let inner_br = to_screen(&Vec2::<Millimeters>::new(w_mm - m, h_mm - m));

    SceneColor::EdgeMargin.color().apply_alpha(cr, 0.10);
    for rect in [
        (origin.x, origin.y, extent.x, inner_tl.y),     // top band
        (origin.x, inner_br.y, extent.x, extent.y),     // bottom band
        (origin.x, inner_tl.y, inner_tl.x, inner_br.y), // left band
        (inner_br.x, inner_tl.y, extent.x, inner_br.y), // right band
    ] {
        if rect.2 > rect.0 && rect.3 > rect.1 {
            cr.rectangle(rect.0, rect.1, rect.2 - rect.0, rect.3 - rect.1);
            let _ = cr.fill();
        }
    }

    cr.set_dash(&[8.0, 5.0], 0.0);
    cr.set_line_width(2.0);
    SceneColor::EdgeMargin.color().apply_alpha(cr, 0.65);
    cr.rectangle(
        inner_tl.x,
        inner_tl.y,
        inner_br.x - inner_tl.x,
        inner_br.y - inner_tl.y,
    );
    let _ = cr.stroke();
    cr.set_dash(&[], 0.0);
}

/// Extra fill alpha at full glow - the working-field highlight on
/// top of the resting 8% fill.
const FIELD_GLOW_ALPHA: f64 = 0.30;
/// Live contact count font size in a field's center block.
const FIELD_COUNT_SIZE: f64 = 22.0;
/// Cumulative stat line font size under the live count.
const FIELD_STAT_SIZE: f64 = 9.0;
/// Baseline gap between the live count and the stat line.
const FIELD_STAT_GAP: f64 = 14.0;

/// Field-set overlay: a dashed, semi-transparent shape per field -
/// the occupancy cells the engine counts. `suppress`-policy sets draw
/// in the field color; `passthrough` sets get a contrasting color so
/// the overlay distinguishes "contacts hidden" from "contacts let
/// through" (FIELD_SET_PASSTHROUGH.md).
fn draw_fields(
    cr: &cairo::Context,
    sets: &[&FieldSet],
    cells: &[FieldCellStats],
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
    to_radius: &impl Fn(Vec2<Millimeters>, Millimeters) -> Pixels,
) {
    for set in sets {
        // Disabled sets stay registered but inert - drawn faint so
        // the overlay still shows their extent.
        let alpha = if set.enabled {
            Alpha::OPAQUE
        } else {
            Alpha::new(0.3)
        };
        let (fill, label) = if set.is_passthrough() {
            (
                SceneColor::PassthroughField,
                SceneColor::PassthroughFieldLabel,
            )
        } else {
            (SceneColor::Field, SceneColor::FieldLabel)
        };
        for field in &set.fields {
            let shape = field_screen_shape(set, field);
            let bounding = shape.bounding_region();
            let tl = to_screen(&Vec2::<Millimeters>::new(
                bounding.x_min.as_f64(),
                bounding.y_min.as_f64(),
            ));
            // Live read plus afterglow: `pending` is undebounced so a
            // tap lights the field immediately; after the lift the
            // fill decays over FIELD_GLOW_MS.
            let cell = cells
                .iter()
                .find(|cell| cell.set == set.name && cell.field == field.name);
            let glow = cell.map_or(0.0, |cell| {
                if !cell.pending.is_zero() {
                    1.0
                } else {
                    cell.last_occupied.map_or(0.0, |at| {
                        let elapsed = at.elapsed();
                        let window = Duration::from_millis(FIELD_GLOW_MS);
                        if elapsed >= window {
                            0.0
                        } else {
                            1.0 - elapsed.as_secs_f64() / window.as_secs_f64()
                        }
                    })
                }
            });

            cr.new_path();
            trace_screen_shape(cr, &shape, to_screen, to_radius);
            fill.color()
                .apply_alpha(cr, alpha * (0.08 + FIELD_GLOW_ALPHA * glow));
            let _ = cr.fill_preserve();
            cr.set_dash(&[6.0, 4.0], 0.0);
            cr.set_line_width(1.5 + glow);
            fill.color().apply_alpha(cr, alpha * (0.6 + 0.4 * glow));
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);

            cr.set_font_size(11.0);
            label.color().apply_alpha(cr, alpha * 0.85);
            cr.move_to(tl.x + 4.0, tl.y + 14.0);
            // Field names alone collide across sets (`field-1` in
            // two sets is ambiguous) - prefix the set name.
            let _ = cr.show_text(&format!("{}/{}", set.name.as_str(), field.name.as_str()));

            if let Some(cell) = cell {
                draw_field_stats(cr, set, cell, label, &bounding, to_screen);
            }
        }
    }
}

/// A field's live center block while it works: the undebounced
/// contact count in large type, the cumulative handled-contact
/// count plus its action label in small type underneath - split by
/// what the set does with the contact (`suppress` counts withheld,
/// `passthrough` counts direct, anything else counts forwarded).
fn draw_field_stats(
    cr: &cairo::Context,
    set: &FieldSet,
    cell: &FieldCellStats,
    label: SceneColor,
    bounding: &Region,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
) {
    let pending = cell.pending.as_u32();
    let suppressed = i64::from(cell.suppressed_total.as_u32());
    let forwarded = i64::from(cell.forwarded_total.as_u32());
    let (total, stat) = if set.suppress {
        (
            cell.suppressed_total.as_u32(),
            fl!(
                language_loader(),
                "field-stat-suppressed",
                count = suppressed
            ),
        )
    } else if set.is_passthrough() {
        (
            cell.forwarded_total.as_u32(),
            fl!(language_loader(), "field-stat-direct", count = forwarded),
        )
    } else {
        (
            cell.forwarded_total.as_u32(),
            fl!(language_loader(), "field-stat-forwarded", count = forwarded),
        )
    };
    if pending == 0 && total == 0 {
        return;
    }
    let center = to_screen(&Vec2::<Millimeters>::new(
        (bounding.x_min.as_f64() + bounding.x_max.as_f64()) / 2.0,
        (bounding.y_min.as_f64() + bounding.y_max.as_f64()) / 2.0,
    ));
    cr.select_font_face("sans", FontSlant::Normal, FontWeight::Bold);
    cr.set_font_size(FIELD_COUNT_SIZE);
    label.color().apply_alpha(cr, Alpha::OPAQUE);
    let mut baseline = center.y + FIELD_COUNT_SIZE / 4.0;
    if pending > 0 {
        let text = pending.to_string();
        if let Ok(extent) = cr.text_extents(&text) {
            cr.move_to(center.x - extent.x_advance() / 2.0, baseline);
            let _ = cr.show_text(&text);
        }
        baseline += FIELD_STAT_GAP;
    }
    cr.select_font_face("sans", FontSlant::Normal, FontWeight::Normal);
    cr.set_font_size(FIELD_STAT_SIZE);
    label.color().apply_alpha(cr, Alpha::new(0.6));
    if let Ok(extent) = cr.text_extents(&stat) {
        cr.move_to(center.x - extent.x_advance() / 2.0, baseline);
        let _ = cr.show_text(&stat);
    }
}

/// Traces a screen-millimeter shape onto the cairo path - `Rect` as a
/// rectangle, `Circle` as an arc, `Polygon` as a closed vertex chain.
/// The `cynic` `Unknown` fallback (and any future variant) degrades
/// to the bounding box.
fn trace_screen_shape(
    cr: &cairo::Context,
    shape: &Shape,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
    to_radius: &impl Fn(Vec2<Millimeters>, Millimeters) -> Pixels,
) {
    match shape {
        Shape::Rect(region) => {
            trace_screen_rect(cr, region, to_screen);
        }
        Shape::Circle(circle) => {
            let center = to_screen(&circle.center);
            let radius = to_radius(circle.center, circle.radius).as_f64();
            cr.arc(center.x, center.y, radius, 0.0, 2.0 * PI);
        }
        Shape::Polygon(polygon) => {
            for (index, point) in polygon.points.iter().enumerate() {
                let screen = to_screen(point);
                if index == 0 {
                    cr.move_to(screen.x, screen.y);
                } else {
                    cr.line_to(screen.x, screen.y);
                }
            }
            cr.close_path();
        }
        #[allow(unreachable_patterns)]
        _ => trace_screen_rect(cr, &shape.bounding_region(), to_screen),
    }
}

/// Traces a screen-millimeter region as a cairo rectangle.
fn trace_screen_rect(
    cr: &cairo::Context,
    region: &Region,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
) {
    let tl = to_screen(&Vec2::<Millimeters>::new(
        region.x_min.as_f64(),
        region.y_min.as_f64(),
    ));
    let br = to_screen(&Vec2::<Millimeters>::new(
        region.x_max.as_f64(),
        region.y_max.as_f64(),
    ));
    cr.rectangle(tl.x, tl.y, br.x - tl.x, br.y - tl.y);
}

/// A field's shape resolved into screen-millimeter space - anchored
/// sets carry local/normalized coordinates relative to their window.
/// Rects resolve through [`field_screen_region`]; circle centers and
/// polygon vertices map through the same anchor transform (the radius
/// scales by the geometric mean - a defensive fallback, since a
/// normalized anchor with a non-rect shape is rejected at
/// registration).
pub(crate) fn field_screen_shape(set: &FieldSet, field: &Field) -> Shape {
    let Some(anchor) = &set.window else {
        return field.shape.clone();
    };
    let width = anchor.width.map(|w| w.as_f64()).unwrap_or(1.0);
    let height = anchor.height.map(|h| h.as_f64()).unwrap_or(1.0);
    let x = anchor.x_offset.as_f64();
    let y = anchor.y_offset.as_f64();
    match &field.shape {
        Shape::Rect(_) => Shape::Rect(field_screen_region(set, field)),
        Shape::Circle(circle) => Shape::Circle(CircleShape {
            center: Vec2::new(x + circle.center.x * width, y + circle.center.y * height),
            radius: Millimeters::new(circle.radius.as_f64() * (width * height).sqrt()),
        }),
        Shape::Polygon(polygon) => Shape::Polygon(PolygonShape {
            points: polygon
                .points
                .iter()
                .map(|point| Vec2::new(x + point.x * width, y + point.y * height))
                .collect(),
        }),
        #[allow(unreachable_patterns)]
        shape => shape.clone(),
    }
}

/// A field's region resolved into screen-millimeter space - anchored
/// sets carry local/normalized regions relative to their window.
pub(crate) fn field_screen_region(set: &FieldSet, field: &Field) -> Region {
    let bounding = field.shape.bounding_region();
    let Some(anchor) = &set.window else {
        return bounding;
    };
    let width = anchor.width.map(|w| w.as_f64()).unwrap_or(1.0);
    let height = anchor.height.map(|h| h.as_f64()).unwrap_or(1.0);
    let x = anchor.x_offset.as_f64();
    let y = anchor.y_offset.as_f64();
    Region {
        x_min: Millimeters::new(x + bounding.x_min.as_f64() * width),
        y_min: Millimeters::new(y + bounding.y_min.as_f64() * height),
        x_max: Millimeters::new(x + bounding.x_max.as_f64() * width),
        y_max: Millimeters::new(y + bounding.y_max.as_f64() * height),
    }
}

/// The seat's anchor point on the surface edge in millimeters - the
/// inverse of `Seat::from_position`: a `Side` anchor picks the edge
/// and `offset` (`HALF` when unpinned) the fraction along it, a
/// `Corner` anchor is the corner point itself. Used for virtual and
/// absent seats, whose organizational pose is all that remains.
pub(crate) fn seat_edge_position(seat: &Seat, bounds: &Rect<Millimeters>) -> Vec2<Millimeters> {
    let (min, size) = (bounds.min, bounds.size);
    match seat.anchor {
        TableAnchor::Side(side) => {
            let offset = seat.offset.unwrap_or(Fraction::HALF).as_f64();
            match side {
                TableSide::Bottom => Vec2::new(min.x + size.x * offset, min.y + size.y),
                TableSide::Left => Vec2::new(min.x, min.y + size.y * offset),
                TableSide::Top => Vec2::new(min.x + size.x * offset, min.y),
                TableSide::Right => Vec2::new(min.x + size.x, min.y + size.y * offset),
            }
        }
        TableAnchor::Corner(corner) => corner.origin(*bounds),
    }
}

/// Millimeter step shared by the grid and the mm rulers - every cell
/// edge lines up with a ruler tick (and vice versa).
const GRID_STEP_MM: f64 = 50.0;

/// Grid overlay: a faint millimeter lattice across the whole surface,
/// mapped through the calibration like everything else (50 mm cells,
/// matching the ruler's millimeter ticks).
fn draw_grid(
    cr: &cairo::Context,
    cal: &Calibration,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
) {
    let w_mm = cal.width_mm().as_f64();
    let h_mm = cal.height_mm().as_f64();
    let origin = to_screen(&Vec2::<Millimeters>::new(0.0, 0.0));
    let extent = to_screen(&Vec2::<Millimeters>::new(w_mm, h_mm));

    SceneColor::Grid.color().apply_alpha(cr, 0.12);
    cr.set_line_width(1.0);
    let mut mm = 0.0;
    while mm <= w_mm {
        let from = to_screen(&Vec2::<Millimeters>::new(mm, 0.0));
        let to = to_screen(&Vec2::<Millimeters>::new(mm, h_mm));
        cr.move_to(from.x, from.y);
        cr.line_to(to.x, to.y);
        let _ = cr.stroke();
        mm += GRID_STEP_MM;
    }
    let mut mm = 0.0;
    while mm <= h_mm {
        let from = to_screen(&Vec2::<Millimeters>::new(0.0, mm));
        let to = to_screen(&Vec2::<Millimeters>::new(w_mm, mm));
        cr.move_to(from.x, from.y);
        cr.line_to(to.x, to.y);
        let _ = cr.stroke();
        mm += GRID_STEP_MM;
    }

    // Border of the usable surface, so the lattice visibly bounds the
    // calibrated area instead of dissolving into the canvas edge.
    SceneColor::Grid.color().apply_alpha(cr, 0.25);
    cr.set_line_width(1.5);
    cr.rectangle(
        origin.x.min(extent.x),
        origin.y.min(extent.y),
        (extent.x - origin.x).abs(),
        (extent.y - origin.y).abs(),
    );
    let _ = cr.stroke();
}

/// Ruler overlay: semi-transparent strips on all four edges - pixel
/// ticks on the min edges (left and top), millimeter ticks on the max
/// edges (right and bottom). The mm ticks share [`GRID_STEP_MM`] with
/// the grid overlay, so every grid line lands on a ruler tick.
fn draw_ruler(
    cr: &cairo::Context,
    canvas: Vec2<Pixels>,
    cal: &Calibration,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
    rotation: DisplayRotation,
) {
    const RULER_W: f64 = 56.0;
    const RULER_H: f64 = 36.0;

    SceneColor::RulerBg.color().apply_alpha(cr, 0.5);
    cr.rectangle(0.0, 0.0, RULER_W, canvas.y);
    cr.rectangle(canvas.x - RULER_W, 0.0, RULER_W, canvas.y);
    cr.rectangle(0.0, 0.0, canvas.x, RULER_H);
    cr.rectangle(0.0, canvas.y - RULER_H, canvas.x, RULER_H);
    let _ = cr.fill();

    cr.set_font_size(10.0);
    SceneColor::Ruler.color().apply_alpha(cr, 0.85);

    // Left edge (x min): pixel ticks every 100 px.
    let mut y = 0.0;
    while y <= canvas.y {
        cr.move_to(RULER_W - 8.0, y);
        cr.line_to(RULER_W, y);
        let _ = cr.stroke();
        cr.move_to(4.0, y + 3.0);
        let _ = cr.show_text(&format!("{y} px"));
        y += 100.0;
    }

    // Top edge (y min): pixel ticks every 100 px.
    let mut x = 0.0;
    while x <= canvas.x {
        cr.move_to(x, RULER_H - 8.0);
        cr.line_to(x, RULER_H);
        let _ = cr.stroke();
        cr.move_to(x + 3.0, 12.0);
        let _ = cr.show_text(&format!("{x} px"));
        x += 100.0;
    }

    // The mm tick axes follow the display rotation: at 90°/270° the
    // surface axes swap, so screen X walks the native y axis and
    // screen Y walks the native x axis (`Deg270` maps x_mm onto
    // screen Y - walking x_mm for the bottom edge collapsed every
    // tick onto the right edge).
    let extent_x = if rotation.swaps_axes() {
        cal.height_mm().as_f64()
    } else {
        cal.width_mm().as_f64()
    };
    let extent_y = if rotation.swaps_axes() {
        cal.width_mm().as_f64()
    } else {
        cal.height_mm().as_f64()
    };

    // Bottom edge (y max): millimeter ticks along screen X.
    let mut mm = 0.0;
    while mm <= extent_x {
        let probe = if rotation.swaps_axes() {
            Vec2::<Millimeters>::new(0.0, mm)
        } else {
            Vec2::<Millimeters>::new(mm, 0.0)
        };
        let x = to_screen(&probe).x;
        if (0.0..=canvas.x).contains(&x) {
            cr.move_to(x, canvas.y - 8.0);
            cr.line_to(x, canvas.y);
            let _ = cr.stroke();
            cr.move_to(x + 3.0, canvas.y - 4.0);
            let _ = cr.show_text(&format!("{mm} mm"));
        }
        mm += GRID_STEP_MM;
    }

    // Right edge (x max): millimeter ticks along screen Y, labels
    // rotated to read bottom-to-top inside the strip.
    let mut mm = 0.0;
    while mm <= extent_y {
        let probe = if rotation.swaps_axes() {
            Vec2::<Millimeters>::new(mm, 0.0)
        } else {
            Vec2::<Millimeters>::new(0.0, mm)
        };
        let y = to_screen(&probe).y;
        if (0.0..=canvas.y).contains(&y) {
            cr.move_to(canvas.x - 8.0, y);
            cr.line_to(canvas.x, y);
            let _ = cr.stroke();
            let _ = cr.save();
            cr.translate(canvas.x - 12.0, y + 4.0);
            cr.rotate(-FRAC_PI_2);
            let _ = cr.show_text(&format!("{mm} mm"));
            let _ = cr.restore();
        }
        mm += GRID_STEP_MM;
    }
}

/// Radial label rotation - the text reads upright from the canvas
/// edge nearest the label (station-label pattern: the text-up vector
/// points toward the canvas center... readable by the player on the
/// label's side).
fn radial_angle(pos: Vec2<Pixels>, center: Vec2<Pixels>) -> RotationRad {
    (pos - center).direction() - RotationRad::QUARTER_TURN
}

/// Draws `text` centered at `(x, y)`, rotated for the nearest canvas
/// edge.
fn draw_radial_text(cr: &cairo::Context, text: &str, pos: Vec2<Pixels>, canvas: Vec2<Pixels>) {
    let _ = cr.save();
    cr.translate(pos.x, pos.y);
    cr.rotate(radial_angle(pos, canvas.half()).as_f64());
    if let Ok(ext) = cr.text_extents(text) {
        cr.move_to(-ext.width() / 2.0, ext.height() / 2.0);
    } else {
        cr.move_to(0.0, 0.0);
    }
    let _ = cr.show_text(text);
    let _ = cr.restore();
}

/// The outward unit direction from `origin` to `pos` - `(0, -1)` when
/// they coincide (label still drifts to the nearest edge).
fn outward_dir(pos: Vec2<Pixels>, origin: Vec2<Pixels>) -> Vec2<Pixels> {
    let delta = pos - origin;
    if delta.magnitude_f64() < 1e-6 {
        Vec2::new(0.0, -1.0)
    } else {
        delta.normalized()
    }
}

/// A pattern-space point rotated by `rad` and translated to `center`
/// (millimeters) - the tangible pose for physical shapes.
fn pose_point(
    point: &Vec2<Millimeters>,
    center: &Vec2<Millimeters>,
    rad: f64,
) -> Vec2<Millimeters> {
    *center + point.rotated(RotationRad::new(rad))
}

/// Traces the declared physical outline of a match (pattern-space
/// shape mapped through the drawn `pose` onto the surface).
fn draw_physical_shape(
    cr: &cairo::Context,
    shape: &PhysicalShape,
    pose: &FigurePose,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
    to_radius: &impl Fn(Vec2<Millimeters>, Millimeters) -> Pixels,
    color: Color<f64>,
    alpha: Alpha,
) {
    let screen_center = to_screen(&pose.center);
    let (scx, scy) = (screen_center.x, screen_center.y);
    let rad = pose.rad;
    match shape {
        PhysicalShape::Circle { radius } => {
            let r_px = to_radius(pose.center, *radius).as_f64();
            cr.arc(scx, scy, r_px, 0.0, 2.0 * std::f64::consts::PI);
        }
        PhysicalShape::Rectangle {
            half_width,
            half_height,
        }
        | PhysicalShape::Ellipse {
            half_width,
            half_height,
        } => {
            let (hw, hh) = (half_width.as_f64(), half_height.as_f64());
            let points: Vec<Vec2<Millimeters>> = match shape {
                PhysicalShape::Rectangle { .. } => vec![
                    Vec2::new(-hw, -hh),
                    Vec2::new(hw, -hh),
                    Vec2::new(hw, hh),
                    Vec2::new(-hw, hh),
                ],
                _ => (0..48)
                    .map(|i| {
                        let t = i as f64 / 48.0 * 2.0 * std::f64::consts::PI;
                        Vec2::new(hw * t.cos(), hh * t.sin())
                    })
                    .collect(),
            };
            for (i, pt) in points.iter().enumerate() {
                let p = to_screen(&pose_point(pt, &pose.center, rad));
                if i == 0 {
                    cr.move_to(p.x, p.y);
                } else {
                    cr.line_to(p.x, p.y);
                }
            }
            cr.close_path();
        }
        PhysicalShape::Polygon { points } => {
            for (i, pt) in points.iter().enumerate() {
                let p = to_screen(&pose_point(pt, &pose.center, rad));
                if i == 0 {
                    cr.move_to(p.x, p.y);
                } else {
                    cr.line_to(p.x, p.y);
                }
            }
            cr.close_path();
        }
    }
    color.apply_alpha(cr, alpha * 0.12);
    let _ = cr.fill_preserve();
    color.apply_alpha(cr, alpha * 0.75);
    cr.set_line_width(2.0);
    let _ = cr.stroke();
}

/// The figure's outline when the profile declares no
/// [`PhysicalShape`]: a simple polygon through the pin geometry - the
/// profile's `ref_points` mapped through the match pose when solved,
/// else the measured contacts.
fn draw_figure_outline(
    cr: &cairo::Context,
    m: &PatternMatch,
    pose: &FigurePose,
    touches: TouchSet<'_>,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
    color: Color<f64>,
    alpha: Alpha,
) {
    let positions = figure_outline_positions(m, pose, touches, to_screen);
    if positions.len() < 3 {
        return;
    }
    for (i, p) in positions.iter().enumerate() {
        if i == 0 {
            cr.move_to(p.x, p.y);
        } else {
            cr.line_to(p.x, p.y);
        }
    }
    cr.close_path();
    color.apply_alpha(cr, alpha * 0.12);
    let _ = cr.fill_preserve();
    color.apply_alpha(cr, alpha * 0.75);
    cr.set_line_width(2.0);
    let _ = cr.stroke();
}

/// A figure's drawn pose: the correspondence-fitted center plus the
/// rotation every layer renders with.
struct FigurePose {
    /// Fitted figure center in millimeters (partial matches correct
    /// the measured centroid for the missing pins).
    center: Vec2<Millimeters>,
    /// Drawn orientation in radians - the tracker's slot-bound
    /// rotation, not the flapping per-frame estimate.
    rad: f64,
}

impl FigurePose {
    /// Resolves the drawn pose: stabilized rotation first, then the
    /// center fitted under that rotation.
    fn of(m: &PatternMatch, tracked: TrackedSet<'_>, touches: TouchSet<'_>) -> Self {
        let rad = stable_rotation(m, tracked, &m.center).as_f64();
        Self {
            center: fitted_center(m, touches, rad),
            rad,
        }
    }
}

/// The rotation a figure is drawn with: a live `TrackedTangible`
/// carries the tracker's smoothed, slot-bound orientation - the raw
/// `m.rotation_rad` re-solves the correspondence per frame and flips
/// between equal-residual mappings on symmetric footprints
/// (near-square pin sets). Nearest tracked figure of the same
/// pattern within the pending window wins; without one the raw
/// estimate stands.
fn stable_rotation(
    m: &PatternMatch,
    tracked: TrackedSet<'_>,
    center_mm: &Vec2<Millimeters>,
) -> RotationRad {
    tracked
        .iter()
        .filter(|tangible| tangible.pattern_id == m.pattern_id)
        .filter(|tangible| tangible.center.distance(center_mm).as_f64() < 50.0)
        .min_by(|a, b| {
            a.center
                .distance(center_mm)
                .partial_cmp(&b.center.distance(center_mm))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|tangible| tangible.rotation_rad)
        .unwrap_or(m.rotation_rad)
}

/// The match's fitted figure center in millimeters. `m.center` is
/// the centroid of the *genuinely matched* contacts - a partial
/// match shifts it toward the surviving pins, and claimed pins never
/// enter it at all. Solved frames vote the template center back out
/// of each contact's ref pin (correspondence ∪ claims). Incumbent
/// frames solve no correspondence: every bound contact takes a
/// template pin by nearest distance - each ref *uniquely*, two
/// contacts grabbing the same pin would bias the vote - and the
/// assignment iterates until it settles under the stabilized
/// rotation. A fully bound figure converges to the bound centroid:
/// all template offsets sum to zero, so the symmetric alternatives
/// agree on the center.
fn fitted_center(m: &PatternMatch, touches: TouchSet<'_>, rad: f64) -> Vec2<Millimeters> {
    let Some(refs) = &m.ref_points else {
        return m.center;
    };
    let ref_center = Vec2::centroid(refs);
    let offsets: Vec<Vec2<Millimeters>> = refs
        .iter()
        .map(|point| (*point - ref_center).rotated(RotationRad::new(rad)))
        .collect();
    let position_of = |index: usize| touches.as_slice().get(index).map(|touch| touch.pos);
    if !m.correspondence.is_empty() {
        let votes = m
            .touch_indices
            .corresponding(&m.correspondence)
            .filter_map(|(touch_index, ref_index)| {
                position_of(touch_index).map(|pos| (pos, Some(ref_index.as_usize())))
            })
            .chain(m.claimed_indices.0.iter().filter_map(|claim| {
                position_of(claim.touch_index).map(|pos| (pos, Some(claim.ref_index.as_usize())))
            }));
        return vote_center(votes, &offsets).unwrap_or(m.center);
    }
    let bound: Vec<Vec2<Millimeters>> = m.all_indices().filter_map(&position_of).collect();
    if bound.is_empty() {
        return m.center;
    }
    let mut center = Vec2::centroid(&bound);
    for _ in 0..4 {
        let predicted: Vec<Vec2<Millimeters>> =
            offsets.iter().map(|offset| center + *offset).collect();
        let assigned = unique_assignment(&bound, &predicted);
        let votes = bound
            .iter()
            .zip(&assigned)
            .map(|(pos, ref_index)| (*pos, *ref_index));
        let Some(next) = vote_center(votes, &offsets) else {
            break;
        };
        center = next;
    }
    center
}

/// Greedy unique pairing of measured points onto template pins:
/// closest pairs first, each template pin bound at most once.
/// Returns the template ref index (or `None` when pins ran out) per
/// measured point.
fn unique_assignment(
    measured: &[Vec2<Millimeters>],
    predicted: &[Vec2<Millimeters>],
) -> Vec<Option<usize>> {
    let mut pairs: Vec<(f64, usize, usize)> = measured
        .iter()
        .enumerate()
        .flat_map(|(touch, pos)| {
            predicted
                .iter()
                .enumerate()
                .map(move |(ref_index, predicted)| (pos.distance_f64(predicted), touch, ref_index))
        })
        .collect();
    pairs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut assigned = vec![None; measured.len()];
    let mut used = vec![false; predicted.len()];
    for (_, touch, ref_index) in pairs {
        if assigned[touch].is_none() && !used[ref_index] {
            assigned[touch] = Some(ref_index);
            used[ref_index] = true;
        }
    }
    assigned
}

/// The mean of `position - rotated offset` over the votes - every
/// bound contact votes the template center back out of its ref pin.
fn vote_center(
    votes: impl Iterator<Item = (Vec2<Millimeters>, Option<usize>)>,
    offsets: &[Vec2<Millimeters>],
) -> Option<Vec2<Millimeters>> {
    let (mut sum_x, mut sum_y, mut count) = (0.0, 0.0, 0u32);
    for (position, ref_index) in votes {
        let Some(offset) = ref_index.and_then(|index| offsets.get(index)) else {
            continue;
        };
        sum_x += position.x - offset.x;
        sum_y += position.y - offset.y;
        count += 1;
    }
    (count > 0).then(|| Vec2::new(sum_x / count as f64, sum_y / count as f64))
}

/// Predicted surface positions of the pins a partial match did not
/// cover: ref indices absent from the solved correspondence, the
/// completion claims and the geometric assignment of bound contacts
/// onto the template pose, mapped through the match pose. A
/// predicted pin landing on a bound contact is covered anyway - that
/// contact *is* the pin, its ref identity just was never solved.
/// Only predictions with no contact nearby are truly missing.
fn missing_ref_positions(
    m: &PatternMatch,
    pose: &FigurePose,
    touches: TouchSet<'_>,
) -> Vec<Vec2<Millimeters>> {
    let Some(refs) = &m.ref_points else {
        return Vec::new();
    };
    let bound: Vec<Vec2<Millimeters>> = m
        .all_indices()
        .filter_map(|index| touches.as_slice().get(index))
        .map(|touch| touch.pos)
        .collect();
    if bound.is_empty() {
        return Vec::new();
    }
    let ref_center = Vec2::centroid(refs);
    let predicted: Vec<Vec2<Millimeters>> = refs
        .iter()
        .map(|point| pose_point(&(*point - ref_center), &pose.center, pose.rad))
        .collect();
    let covered: HashSet<usize> = m
        .correspondence
        .iter()
        .map(|index| index.as_usize())
        .chain(
            m.claimed_indices
                .0
                .iter()
                .map(|claim| claim.ref_index.as_usize()),
        )
        .chain(unique_assignment(&bound, &predicted).into_iter().flatten())
        .collect();
    predicted
        .into_iter()
        .enumerate()
        .filter(|(index, _)| !covered.contains(index))
        .map(|(_, point)| point)
        .filter(|predicted| {
            bound
                .iter()
                .all(|pos| pos.distance_f64(predicted) > MISSING_COVER_MM)
        })
        .collect()
}

/// A predicted pin position within this radius of a genuinely
/// matched contact counts as covered by that contact - the pin is
/// touched, its ref identity just was never solved.
const MISSING_COVER_MM: f64 = 15.0;

/// The matched figure's outline in screen pixels - angular-sorted
/// around its centroid so the polygon stays simple regardless of the
/// declaration order the pattern's `points` were captured in.
fn figure_outline_positions(
    m: &PatternMatch,
    pose: &FigurePose,
    touches: TouchSet<'_>,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
) -> Vec<Vec2<Pixels>> {
    let mut positions: Vec<Vec2<Pixels>> = if let Some(refs) = &m.ref_points {
        let ref_center = Vec2::centroid(refs);
        refs.iter()
            .map(|p| to_screen(&pose_point(&(*p - ref_center), &pose.center, pose.rad)))
            .collect()
    } else {
        m.all_indices()
            .filter_map(|idx| match_pos(touches, to_screen, idx))
            .collect()
    };
    let n = positions.len() as f64;
    let cx = positions.iter().map(|p| p.x).sum::<f64>() / n;
    let cy = positions.iter().map(|p| p.y).sum::<f64>() / n;
    positions.sort_by(|a, b| {
        (a.y - cy)
            .atan2(a.x - cx)
            .partial_cmp(&(b.y - cy).atan2(b.x - cx))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    positions
}

/// The declared profile color for `pattern_id`, falling back to the
/// hash palette.
pub(crate) fn match_color(styles: &[PatternStyle], pattern_id: PatternId) -> Color<f64> {
    styles
        .iter()
        .find(|style| style.pattern_id == pattern_id)
        .and_then(|style| style.color)
        .map(|color| color.0)
        .unwrap_or_else(|| figure_color(pattern_id))
}

/// Positions overlay: mm + pixel coordinates at every touch point,
/// tangible center and field-set field - labels sit outside the
/// object along the canvas-radial direction with a leader line,
/// rotated to read from the nearest edge.
fn draw_positions(
    cr: &cairo::Context,
    touches: TouchSet<'_>,
    matches: &[PatternMatch],
    tracked: TrackedSet<'_>,
    field_sets: &[FieldSet],
    canvas: Vec2<Pixels>,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
) {
    cr.select_font_face("Sans", FontSlant::Normal, FontWeight::Normal);
    cr.set_font_size(11.0);

    // Which match owns each contact - matched labels anchor on the
    // figure center so they clear the object.
    let mut anchor_of: HashMap<usize, Vec2<Pixels>> = HashMap::new();
    let mut extent_of: HashMap<usize, f64> = HashMap::new();
    for m in matches {
        let center = to_screen(&m.center);
        let extent = m
            .touch_indices
            .iter()
            .filter_map(|&idx| match_pos(touches, to_screen, idx))
            .map(|p| p.distance_f64(&center))
            .fold(0.0_f64, f64::max);
        for &idx in &m.touch_indices {
            anchor_of.insert(idx, center);
            extent_of.insert(idx, extent);
        }
    }
    let canvas_center = canvas.half();

    for (i, touch) in touches.iter().enumerate() {
        let anchor = anchor_of.get(&i).copied().unwrap_or(canvas_center);
        let offset = extent_of.get(&i).copied().unwrap_or(0.0) + 40.0;
        draw_position_label(cr, &touch.pos, &anchor, offset, canvas, to_screen);
    }
    for tangible in tracked.iter() {
        draw_position_label(
            cr,
            &tangible.center,
            &canvas_center,
            40.0,
            canvas,
            to_screen,
        );
    }
    for set in field_sets {
        for field in &set.fields {
            let region = field_screen_region(set, field);
            let anchor = Vec2::<Pixels>::new(region.center().x, region.center().y);
            draw_position_label(cr, &region.center(), &anchor, 40.0, canvas, to_screen);
        }
    }
}

/// Writes the `x_mm,y_mm mm | x_px,y_px px` label at a radial offset
/// from `anchor`, with a leader line back to the point and the text
/// rotated for the nearest canvas edge.
fn draw_position_label(
    cr: &cairo::Context,
    pos: &Vec2<Millimeters>,
    anchor: &Vec2<Pixels>,
    offset: f64,
    canvas: Vec2<Pixels>,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
) {
    let p = to_screen(pos);
    let dir = outward_dir(p, *anchor);
    let label = p + dir * offset;

    SceneColor::Label.color().apply_alpha(cr, 0.4);
    cr.set_line_width(0.8);
    cr.move_to(p.x, p.y);
    cr.line_to(label.x, label.y);
    let _ = cr.stroke();

    SceneColor::Label.color().apply_alpha(cr, 0.85);
    draw_radial_text(
        cr,
        &format!(
            "{},{} mm | {},{} px",
            pos.x.round() as i64,
            pos.y.round() as i64,
            p.x.round() as i64,
            p.y.round() as i64
        ),
        label,
        canvas,
    );
}

/// Training view: complete-graph point set + stability status.
fn draw_training(
    cr: &cairo::Context,
    touches: TouchSet<'_>,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
    s: &SharedState,
) {
    let count = touches.len();
    if count == 0 {
        SceneColor::EmptyState.color().apply(cr);
        cr.set_font_size(22.0);
        cr.move_to(20.0, 40.0);
        let _ = cr.show_text(&fl!(language_loader(), "place-figure"));
        return;
    }

    // Draw all pairwise connections (complete graph).
    let line_alpha = if s.stable {
        Alpha::new(0.6)
    } else {
        Alpha::new(0.25)
    };
    cr.set_line_width(2.0);
    SceneColor::TouchLine.color().apply_alpha(cr, line_alpha);
    for i in 0..count {
        for j in (i + 1)..count {
            let p1 = to_screen(&touches[i].pos);
            let p2 = to_screen(&touches[j].pos);
            cr.move_to(p1.x, p1.y);
            cr.line_to(p2.x, p2.y);
            let _ = cr.stroke();
        }
    }

    // Touch points as circles.
    let point_color = if s.stable {
        SceneColor::TouchStable.color()
    } else {
        SceneColor::TouchUnstable.color()
    };
    for tp in touches {
        let p = to_screen(&tp.pos);
        point_color.apply(cr);
        cr.arc(p.x, p.y, 12.0, 0.0, 2.0 * std::f64::consts::PI);
        let _ = cr.fill();

        // Ring.
        SceneColor::White.color().apply(cr);
        cr.set_line_width(2.0);
        cr.arc(p.x, p.y, 12.0, 0.0, 2.0 * std::f64::consts::PI);
        let _ = cr.stroke();
    }

    // Status text top left.
    SceneColor::White.color().apply(cr);
    cr.set_font_size(20.0);
    cr.move_to(20.0, 30.0);
    let status_text = if count < 3 {
        fl!(language_loader(), "wait-for-points", count = (count as i64))
    } else if s.stable {
        fl!(language_loader(), "stable-status", count = (count as i64))
    } else {
        fl!(
            language_loader(),
            "stabilizing-status",
            stable = (s.stable_frames as i64),
            threshold = (STABLE_THRESHOLD as i64),
            count = (count as i64)
        )
    };
    let _ = cr.show_text(&status_text);

    // Coordinates next to the points.
    cr.set_font_size(12.0);
    SceneColor::CoordText.color().apply(cr);
    for (i, tp) in touches.iter().enumerate() {
        let p = to_screen(&tp.pos);
        cr.move_to(p.x + 16.0, p.y - 12.0);
        let _ = cr.show_text(&fl!(
            language_loader(),
            "pin-label",
            index = (i as i64),
            x = (tp.pos.x.round() as i64),
            y = (tp.pos.y.round() as i64)
        ));
    }
}

/// Live view: matched figures with names + unmatched points dimmed.
/// Render-relevant state bundle for [`draw_live`] - profile styles,
/// debug flags, render mode and canvas dims in one struct so the
/// signature stays small.
struct LiveStyle<'a> {
    /// Declared profile colors/shapes (`SharedState::pattern_styles`).
    styles: &'a [PatternStyle],
    /// Profile bounding-box debug overlay flag.
    profile_bounds: bool,
    /// Which figure layers to draw.
    render_mode: TangibleRenderMode,
    /// Complete-graph edge overlay flag.
    vertices: bool,
    /// 0° orientation wedge flag.
    rotation_marker: bool,
    /// Canvas extent in pixels.
    canvas: Vec2<Pixels>,
}

fn draw_live(
    cr: &cairo::Context,
    touches: TouchSet<'_>,
    matches: &[PatternMatch],
    tracked: TrackedSet<'_>,
    live: &LiveStyle<'_>,
    to_screen: &impl Fn(&Vec2<Millimeters>) -> Vec2<Pixels>,
    to_radius: &impl Fn(Vec2<Millimeters>, Millimeters) -> Pixels,
) {
    let styles = live.styles;
    let profile_bounds = live.profile_bounds;
    let render_mode = live.render_mode;
    let canvas = live.canvas;
    // Collect matched indices.
    let mut matched_indices: HashSet<usize> = HashSet::new();
    for m in matches {
        for idx in m.all_indices() {
            matched_indices.insert(idx);
        }
    }

    // Profile bounding boxes - the Parameters card's debugging
    // toggle draws each matched figure's occupied extent (dashed).
    // Partials span the full figure: the predicted positions of pins
    // without a contact join the measured ones.
    if profile_bounds {
        for m in matches {
            let pose = FigurePose::of(m, tracked, touches);
            let mut x_min = f64::INFINITY;
            let mut y_min = f64::INFINITY;
            let mut x_max = f64::NEG_INFINITY;
            let mut y_max = f64::NEG_INFINITY;
            for p in m
                .all_indices()
                .filter_map(|idx| match_pos(touches, to_screen, idx))
                .chain(
                    missing_ref_positions(m, &pose, touches)
                        .iter()
                        .map(to_screen),
                )
            {
                x_min = x_min.min(p.x);
                y_min = y_min.min(p.y);
                x_max = x_max.max(p.x);
                y_max = y_max.max(p.y);
            }
            if !x_min.is_finite() {
                continue;
            }
            let color = figure_color(m.pattern_id);
            cr.set_dash(&[4.0, 4.0], 0.0);
            cr.set_line_width(1.5);
            color.apply_alpha(cr, 0.6);
            cr.rectangle(
                x_min - 24.0,
                y_min - 24.0,
                x_max - x_min + 48.0,
                y_max - y_min + 48.0,
            );
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);
        }
    }

    let draw_points = matches!(
        render_mode,
        TangibleRenderMode::TouchPoints | TangibleRenderMode::TouchPointsAndPhysicalGeometry
    );
    let draw_shape = matches!(
        render_mode,
        TangibleRenderMode::PhysicalGeometry | TangibleRenderMode::TouchPointsAndPhysicalGeometry
    );

    // Draw figures (shape + lines + name).
    for m in matches {
        let color = match_color(styles, m.pattern_id);
        // Pending (unconfirmed partial spawn) - dim the whole figure.
        let pending = tracked.iter().any(|t| {
            t.pending
                && t.pattern_id == m.pattern_id
                && t.center.distance(&m.center).as_f64() < 50.0
        });
        let alpha = if pending {
            Alpha::new(0.25)
        } else {
            Alpha::OPAQUE
        };
        let n = m.touch_indices.len();
        if n < 2 {
            continue;
        }
        // The drawn pose couples the correspondence-fitted center
        // (a partial match's measured centroid shifts toward the
        // surviving pins) with the tracker's slot-bound rotation -
        // the raw per-frame estimate flips between equal-residual
        // mappings on symmetric footprints.
        let pose = FigurePose::of(m, tracked, touches);
        let center = to_screen(&pose.center);
        let measured: Vec<Vec2<Pixels>> = m
            .all_indices()
            .filter_map(|idx| match_pos(touches, to_screen, idx))
            .collect();
        let missing: Vec<Vec2<Pixels>> = missing_ref_positions(m, &pose, touches)
            .iter()
            .map(to_screen)
            .collect();

        // Declared physical outline beneath the contact visuals -
        // profiles without a `[shape]` fall back to a polygon through
        // their pin geometry.
        if draw_shape {
            if let Some(shape) = styles
                .iter()
                .find(|style| style.pattern_id == m.pattern_id)
                .and_then(|style| style.shape.as_ref())
            {
                draw_physical_shape(cr, shape, &pose, to_screen, to_radius, color, alpha);
            } else {
                draw_figure_outline(cr, m, &pose, touches, to_screen, color, alpha);
            }
        }

        // Complete graph between the figure's contacts - the Profiles
        // card's Vertices toggle (independent of the points layer).
        // Edges incident to a missing pin dash toward its predicted
        // position, and the pin itself gets a dashed ring.
        if live.vertices {
            color.apply_alpha(cr, alpha * 0.5);
            cr.set_line_width(2.5);
            for i in 0..measured.len() {
                for j in (i + 1)..measured.len() {
                    cr.move_to(measured[i].x, measured[i].y);
                    cr.line_to(measured[j].x, measured[j].y);
                    let _ = cr.stroke();
                }
            }
            if !missing.is_empty() {
                cr.set_dash(&[6.0, 4.0], 0.0);
                for (i, pos) in missing.iter().enumerate() {
                    for (j, p) in measured.iter().chain(&missing).enumerate() {
                        // Once per pair: skip the pin itself and every
                        // missing-missing edge's second direction.
                        if j >= measured.len() + i {
                            continue;
                        }
                        cr.move_to(pos.x, pos.y);
                        cr.line_to(p.x, p.y);
                        let _ = cr.stroke();
                    }
                    cr.arc(pos.x, pos.y, 14.0, 0.0, 2.0 * PI);
                    let _ = cr.stroke();
                }
                cr.set_dash(&[], 0.0);
            }
        }

        if draw_points {
            // Touch points - claimed pins get a dashed ring: they are
            // real contacts, but bound via missing-pin completion
            // rather than the fingerprint itself.
            for &idx in &m.touch_indices {
                let Some(p) = match_pos(touches, to_screen, idx) else {
                    continue;
                };
                color.apply_alpha(cr, alpha);
                cr.arc(p.x, p.y, 14.0, 0.0, 2.0 * PI);
                let _ = cr.fill();
                SceneColor::White.color().apply(cr);
                cr.set_line_width(2.0);
                cr.arc(p.x, p.y, 14.0, 0.0, 2.0 * PI);
                let _ = cr.stroke();
            }
            for idx in m.claimed_indices.touch_indices() {
                let Some(p) = match_pos(touches, to_screen, idx) else {
                    continue;
                };
                color.apply_alpha(cr, alpha);
                cr.arc(p.x, p.y, 14.0, 0.0, 2.0 * PI);
                let _ = cr.fill();
                SceneColor::White.color().apply(cr);
                cr.set_line_width(2.0);
                cr.set_dash(&[3.0, 3.0], 0.0);
                cr.arc(p.x, p.y, 14.0, 0.0, 2.0 * PI);
                let _ = cr.stroke();
                cr.set_dash(&[], 0.0);
            }
        }

        // Figure extent in screen px - the name labels radially
        // outside it, the 0° marker reaches past it. Measured and
        // predicted pin positions both count - a partial match keeps
        // the figure's full reach.
        let extent = measured
            .iter()
            .chain(&missing)
            .map(|p| p.distance_f64(&center))
            .fold(0.0_f64, f64::max);

        // 0° marker: a wedge along the pattern's orientation axis,
        // reaching past the profile bounds so a solid tangible body
        // cannot hide the part drawn inside its own footprint.
        let tip_mm = pose.center + Vec2::<Millimeters>::from_polar(1.0, RotationRad::new(pose.rad));
        let tip = to_screen(&tip_mm);
        let delta = tip - center;
        if live.rotation_marker && delta.magnitude_f64() > 1e-6 {
            let dir = delta.normalized();
            let mark_end = center + dir * (extent + 48.0);
            color.apply_alpha(cr, alpha * 0.9);
            cr.set_line_width(3.0);
            cr.move_to(center.x, center.y);
            cr.line_to(mark_end.x, mark_end.y);
            let _ = cr.stroke();
            // Arrowhead: two wings swept back from the tip.
            for sign in [1.0_f64, -1.0] {
                let wing = mark_end + dir.rotated(RotationRad::new(PI + sign * 0.45)) * 14.0;
                cr.move_to(mark_end.x, mark_end.y);
                cr.line_to(wing.x, wing.y);
            }
            let _ = cr.stroke();
            // Orientation in degrees, centered just past the tip.
            cr.select_font_face("Sans", FontSlant::Normal, FontWeight::Bold);
            cr.set_font_size(13.0);
            let degrees = format!("{:.0}°", pose.rad.to_degrees().rem_euclid(360.0));
            if let Ok(extents) = cr.text_extents(&degrees) {
                let label = mark_end + dir * 26.0;
                cr.move_to(
                    label.x - extents.width() / 2.0,
                    label.y + extents.height() / 2.0,
                );
                let _ = cr.show_text(&degrees);
            }
        }

        // Name: radial label outside the figure extent, rotated for
        // the nearest canvas edge.
        let dir = outward_dir(center, canvas.half());
        let label = center + dir * (extent + 46.0);
        SceneColor::White.color().apply_alpha(cr, alpha);
        cr.select_font_face("Sans", FontSlant::Normal, FontWeight::Bold);
        cr.set_font_size(22.0);
        draw_radial_text(cr, m.pattern_name.as_str(), label, canvas);
    }

    // Unmatched touch points (gray).
    for (i, tp) in touches.iter().enumerate() {
        if matched_indices.contains(&i) {
            continue;
        }
        let p = to_screen(&tp.pos);
        SceneColor::TouchDim.color().apply(cr);
        cr.arc(p.x, p.y, 8.0, 0.0, 2.0 * PI);
        let _ = cr.fill();
    }
}
