//! The spells card - the registered gesture spells (name, owner,
//! enabled state, gesture shape, arming) as a movable card on the
//! `FloatingBoard` (concepts/planned/GUI.md §3 + concepts/SPELLS.md).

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
use smearor_commons_drawing::CairoTarget;
use smearor_commons_drawing::DrawIndicatorOps;
use smearor_commons_drawing::StatusDot;
use smearor_commons_geometry::Circle;
use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::Size;
use smearor_commons_geometry::Vec2;
use tangible_objects_model::SpellArming;
use tangible_objects_model::SpellName;
use tangible_objects_runtime::ControlCommand;

use crate::folded_badge::count_badge;
use crate::gui_mode::GuiMode;
use crate::language_loader;
use crate::scene_palette::SceneColor;
use crate::seats_card::crosshair_icon;
use crate::shared_state::SharedState;
use crate::shared_state::send_command;

/// Freshness window of the `Match` column - `s.last_spell` fades out
/// after this many ticks so a stale match does not read as live.
const LAST_MATCH_FRESH: Duration = Duration::from_secs(2);

/// Widgets of one spell row - kept across ticks so only the volatile
/// cells rewrite.
struct SpellRowWidgets {
    /// The spell this row displays.
    name: SpellName,
    /// Registering application cell.
    owner: Label,
    /// Finger dots - one `StatusDot` per template stroke; the tick
    /// queues a redraw because candidate state and diagnostics move
    /// without registration changes.
    fingers: DrawingArea,
    /// Enable toggle - sends `SetSpellEnabled`.
    enabled: ToggleButton,
    /// `toggled` connection - the sync blocks it while writing the
    /// button so `set_active` cannot echo `SetSpellEnabled` back to
    /// the device loop.
    enabled_signal: SignalHandlerId,
    /// Toggle the user requested (`SetSpellEnabled` was sent) but
    /// `s.spell_rows` has not confirmed yet - the sync leaves the
    /// button alone while it pends so it cannot snap back.
    enabled_pending: Rc<Cell<Option<(bool, Instant)>>>,
    /// Corridor spinner - sends `SetSpellCorridor`.
    corridor: gtk4::SpinButton,
    /// `value-changed` connection - the sync blocks it while writing
    /// so `set_value` cannot echo `SetSpellCorridor` back.
    corridor_signal: SignalHandlerId,
    /// Corridor the user set (`SetSpellCorridor` sent) but
    /// `s.spell_rows` has not confirmed yet - same pending window
    /// as `enabled_pending`.
    corridor_pending: Rc<Cell<Option<(f64, Instant)>>>,
    /// Last-match score cell - shows the winning deviation while
    /// `s.last_spell` names this row.
    last: Label,
    /// Positioning marker toggle - writes the spell's name into
    /// `s.spell_markers` so `draw_spell_markers` sketches its arming
    /// region and template strokes on the surface.
    positioning: ToggleButton,
    /// `toggled` connection - the row-rebuild sync blocks it while
    /// restoring `s.spell_markers` membership.
    positioning_signal: SignalHandlerId,
}

/// Short arming label for the row cell (SPELLS.md's trigger modes).
fn arming_label(arming: &SpellArming) -> String {
    match arming {
        SpellArming::ExclusiveZone { .. } => fl!(language_loader(), "spell-arming-exclusive-zone"),
        SpellArming::StartSpot { .. } => fl!(language_loader(), "spell-arming-start-spot"),
        SpellArming::FiveFingerTap { .. } => fl!(language_loader(), "spell-arming-five-finger-tap"),
        SpellArming::TangibleChord { .. } => fl!(language_loader(), "spell-arming-tangible-chord"),
        SpellArming::Free => fl!(language_loader(), "spell-arming-free"),
    }
}

/// Builds the spells-card content: a `Name | Owner | Enabled |
/// Fingers | Arming | Corridor | Scale | Match | Remove` grid
/// refreshed from [`SharedState`] every 100 ms. Rows rebuild only
/// when the registered set changes; the volatile cells (enabled flag,
/// last-match score) update in place. The folded-content badge shows
/// `enabled/registered` spells alongside the card body.
pub fn create_spells_card(state: &Arc<Mutex<SharedState>>) -> (GtkBox, GtkBox) {
    let grid = Grid::new();
    grid.set_column_spacing(10);
    grid.set_row_spacing(4);
    for (column, header) in [
        fl!(language_loader(), "col-name"),
        fl!(language_loader(), "col-owner"),
        fl!(language_loader(), "col-enabled"),
        fl!(language_loader(), "col-fingers"),
        fl!(language_loader(), "col-arming"),
        fl!(language_loader(), "col-corridor"),
        fl!(language_loader(), "col-scale"),
        fl!(language_loader(), "col-match"),
        fl!(language_loader(), "spell-pos"),
        fl!(language_loader(), "spell-remove"),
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
        "preferences-desktop-keyboard-shortcuts-symbolic",
        &fl!(language_loader(), "card-spells-title"),
    );

    // Mode toggles on top of the spell rows: visualization mirrors
    // the overlay switch (`SetSpellsVisible` like the visualization
    // card's toggle), training flips the GUI-local
    // `GuiMode::SpellTraining` capture view like the info card's
    // mode cycler. Both sync back from `s` in the tick.
    let toggles = GtkBox::new(Orientation::Horizontal, 6);
    let visualize = ToggleButton::with_label(&fl!(language_loader(), "spell-toggle-visualize"));
    visualize.set_active(state.lock().map(|s| s.spells_visible).unwrap_or_default());
    let state_visualize = state.clone();
    visualize.connect_toggled(move |button| {
        send_command(
            &state_visualize,
            ControlCommand::SetSpellsVisible(button.is_active()),
        );
    });
    toggles.append(&visualize);
    let training = ToggleButton::with_label(&fl!(language_loader(), "spell-toggle-training"));
    training.set_active(
        state
            .lock()
            .map(|s| s.mode == GuiMode::SpellTraining)
            .unwrap_or_default(),
    );
    let state_training = state.clone();
    let training_signal = training.connect_toggled(move |button| {
        // `lock()` lands every user write; the tick's sync blocks
        // this signal so its `set_active` cannot re-enter the state
        // lock (a blocking lock() re-entered from the tick would
        // self-deadlock the main thread).
        if let Ok(mut s) = state_training.lock() {
            s.mode = if button.is_active() {
                GuiMode::SpellTraining
            } else {
                GuiMode::Live
            };
            s.stable_frames = 0;
            s.stable = false;
        }
    });
    toggles.append(&training);

    let rows: Rc<RefCell<Vec<SpellRowWidgets>>> = Rc::new(RefCell::new(Vec::new()));
    let state_tick = state.clone();
    let rows_tick = rows.clone();
    let grid_tick = grid.clone();
    let visualize_tick = visualize.clone();
    let training_tick = training.clone();
    let last_signature = Rc::new(Cell::new(0u64));
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        let grid = &grid_tick;
        let s = match state_tick.lock() {
            Ok(s) => s,
            Err(_) => return ControlFlow::Continue,
        };
        // `set_active` emits `toggled` too - the sync only writes on
        // a real change, so the echo stays a no-op (`SetSpellsVisible`
        // is idempotent, the mode write lands on the same variant).
        if visualize_tick.is_active() != s.spells_visible {
            visualize_tick.set_active(s.spells_visible);
        }
        let spell_training = s.mode == GuiMode::SpellTraining;
        if training_tick.is_active() != spell_training {
            training_tick.block_signal(&training_signal);
            training_tick.set_active(spell_training);
            training_tick.unblock_signal(&training_signal);
        }
        let enabled = s.spell_rows.iter().filter(|spell| spell.enabled).count();
        let badge = format!("{enabled} / {}", s.spell_rows.len());
        if badge_count.label() != badge {
            badge_count.set_label(&badge);
        }
        // The finger dots read `spell_candidates` and
        // `spell_diagnostics` - both only ever move together with
        // the touch stream, so the hot signature covers them.
        let signature = s.hot_signature();
        let live_changed = signature != last_signature.replace(signature);
        let mut rows = rows_tick.borrow_mut();
        if rows
            .iter()
            .map(|row| row.name.as_str())
            .ne(s.spell_rows.iter().map(|row| row.name.as_str()))
        {
            // Registration set changed - drop every data row below the
            // header and rebuild in `s.spell_rows` order.
            let row_count = rows.len() as i32;
            rows.clear();
            for _ in 0..row_count {
                grid.remove_row(1);
            }
            for (index, spell) in s.spell_rows.iter().enumerate() {
                let name = Label::new(Some(spell.name.as_str()));
                name.set_halign(Align::Start);
                let owner = Label::new(None);
                owner.set_halign(Align::Start);
                let enabled = ToggleButton::new();
                enabled.set_icon_name("object-select-symbolic");
                enabled.set_halign(Align::Start);
                let spell_name = spell.name.clone();
                let state_enabled = state_tick.clone();
                let enabled_pending = Rc::new(Cell::new(None));
                let enabled_signal = {
                    let enabled_pending = enabled_pending.clone();
                    enabled.connect_toggled(move |button| {
                        let active = button.is_active();
                        enabled_pending.set(Some((active, Instant::now())));
                        send_command(
                            &state_enabled,
                            ControlCommand::SetSpellEnabled {
                                name: spell_name.clone(),
                                enabled: active,
                            },
                        );
                    })
                };
                // Finger dots: one `StatusDot` per template stroke in
                // `figure_color(index)` - lit while the spell is a
                // live candidate, verdict-colored (green inside /
                // red outside corridor) by the last episode's
                // per-stroke diagnostics.
                let fingers = fingers_area(
                    state_tick.clone(),
                    spell.name.clone(),
                    spell.fingers.as_usize(),
                );
                fingers.set_halign(Align::Start);
                fingers.set_valign(Align::Center);
                let arming = Label::new(Some(&arming_label(&spell.arming)));
                arming.set_halign(Align::Start);
                // Corridor spinner - the row's match tolerance,
                // editable via `SetSpellCorridor` (session-scoped,
                // Save commits it like the enabled toggles).
                let corridor = gtk4::SpinButton::with_range(1.0, 200.0, 1.0);
                corridor.set_digits(0);
                corridor.set_value(spell.corridor.as_f64());
                corridor.set_width_chars(4);
                corridor.set_halign(Align::Start);
                let spell_name_corridor = spell.name.clone();
                let state_corridor = state_tick.clone();
                let corridor_pending = Rc::new(Cell::new(None));
                let corridor_signal = {
                    let corridor_pending = corridor_pending.clone();
                    corridor.connect_value_changed(move |button| {
                        let value = button.value();
                        corridor_pending.set(Some((value, Instant::now())));
                        send_command(
                            &state_corridor,
                            ControlCommand::SetSpellCorridor {
                                name: spell_name_corridor.clone(),
                                corridor: Millimeters::new(value),
                            },
                        );
                    })
                };
                let scale = Label::new(Some(if spell.scale_invariant { "✓" } else { "–" }));
                scale.set_halign(Align::Start);
                let last = Label::new(None);
                last.set_halign(Align::Start);
                // Fixed cell width so the shifting "xx mm" / "–"
                // values don't make the trailing columns jitter.
                last.set_width_chars(6);
                last.set_xalign(0.0);
                let positioning = ToggleButton::new();
                positioning.set_child(Some(&crosshair_icon()));
                positioning.set_halign(Align::Start);
                positioning.set_tooltip_text(Some(&fl!(language_loader(), "seat-position")));
                let spell_name_positioning = spell.name.as_str().to_string();
                let state_positioning = state_tick.clone();
                let positioning_signal = positioning.connect_toggled(move |button| {
                    if let Ok(mut s) = state_positioning.lock() {
                        if button.is_active() {
                            s.spell_markers.insert(spell_name_positioning.clone());
                        } else {
                            s.spell_markers.remove(&spell_name_positioning);
                        }
                    }
                });
                let remove = Button::from_icon_name("user-trash-symbolic");
                let spell_name_remove = spell.name.clone();
                let state_remove = state_tick.clone();
                remove.connect_clicked(move |_| {
                    send_command(
                        &state_remove,
                        ControlCommand::UnregisterSpell {
                            name: spell_name_remove.clone(),
                        },
                    );
                });
                let row = index as i32 + 1;
                grid.attach(&name, 0, row, 1, 1);
                grid.attach(&owner, 1, row, 1, 1);
                grid.attach(&enabled, 2, row, 1, 1);
                grid.attach(&fingers, 3, row, 1, 1);
                grid.attach(&arming, 4, row, 1, 1);
                grid.attach(&corridor, 5, row, 1, 1);
                grid.attach(&scale, 6, row, 1, 1);
                grid.attach(&last, 7, row, 1, 1);
                grid.attach(&positioning, 8, row, 1, 1);
                grid.attach(&remove, 9, row, 1, 1);
                rows.push(SpellRowWidgets {
                    name: spell.name.clone(),
                    owner,
                    fingers,
                    enabled,
                    enabled_signal,
                    enabled_pending,
                    corridor,
                    corridor_signal,
                    corridor_pending,
                    last,
                    positioning,
                    positioning_signal,
                });
            }
        }
        for (spell, row) in s.spell_rows.iter().zip(rows.iter()) {
            let owner = spell
                .owner
                .as_ref()
                .map(|owner| owner.as_str())
                .unwrap_or("–");
            if row.owner.label() != owner {
                row.owner.set_label(owner);
            }
            if live_changed {
                row.fingers.queue_draw();
            }
            // `set_active` emits `toggled` too - a write inside the
            // user's ~100 ms toggle window would re-fire the command
            // echo before the original ever confirmed. Skip writes
            // while a user toggle is unconfirmed and block the
            // handler around real syncs.
            let confirmed = match row.enabled_pending.get() {
                Some((requested, _)) if requested == spell.enabled => true,
                Some((_, at)) if at.elapsed() < Duration::from_millis(500) => false,
                _ => true,
            };
            if confirmed {
                row.enabled_pending.set(None);
                if row.enabled.is_active() != spell.enabled {
                    row.enabled.block_signal(&row.enabled_signal);
                    row.enabled.set_active(spell.enabled);
                    row.enabled.unblock_signal(&row.enabled_signal);
                }
            }
            // Corridor spinner: same pending/block pattern as the
            // enabled toggle - a user spin inside its ~100 ms window
            // must not snap back before the engine confirms.
            let corridor_confirmed = match row.corridor_pending.get() {
                Some((requested, _)) if (requested - spell.corridor.as_f64()).abs() < 0.5 => true,
                Some((_, at)) if at.elapsed() < Duration::from_millis(500) => false,
                _ => true,
            };
            if corridor_confirmed {
                row.corridor_pending.set(None);
                if (row.corridor.value() - spell.corridor.as_f64()).abs() > 0.5 {
                    row.corridor.block_signal(&row.corridor_signal);
                    row.corridor.set_value(spell.corridor.as_f64());
                    row.corridor.unblock_signal(&row.corridor_signal);
                }
            }
            let last = s
                .last_spell
                .as_ref()
                .filter(|(matched, at)| {
                    matched.name == spell.name && at.elapsed() < LAST_MATCH_FRESH
                })
                .map(|(matched, _)| format!("{:.0} mm", matched.score.as_f64()))
                .unwrap_or_else(|| "–".to_string());
            if row.last.label() != last {
                row.last.set_label(&last);
            }
            // Rows rebuild on registration changes - restore the
            // marker toggle from `s.spell_markers` (signal blocked so
            // the sync cannot echo a state write back into the set).
            let marked = s.spell_markers.contains(spell.name.as_str());
            if row.positioning.is_active() != marked {
                row.positioning.block_signal(&row.positioning_signal);
                row.positioning.set_active(marked);
                row.positioning.unblock_signal(&row.positioning_signal);
            }
        }
        ControlFlow::Continue
    });

    let body = GtkBox::new(Orientation::Vertical, 6);
    body.append(&toggles);
    body.append(&grid);
    // Toggles and removals are session-scoped; the Save button
    // commits the whole live set via `PersistSpells` (writes store
    // files for live spells, deletes entries for removed ones).
    let save = Button::with_label(&fl!(language_loader(), "spell-save"));
    save.set_halign(Align::End);
    let state_save = state.clone();
    save.connect_clicked(move |_| {
        send_command(&state_save, ControlCommand::PersistSpells);
    });
    body.append(&save);
    (body, badge)
}

/// Horizontal pitch of one finger dot in the `fingers` column.
const FINGER_DOT_PITCH: f64 = 22.0;
/// Radius of a finger dot.
const FINGER_DOT_RADIUS: f64 = 6.0;
/// Drawing height of the fingers cell.
const FINGERS_HEIGHT: i32 = 30;

/// The `fingers` column cell - one `StatusDot` per template stroke.
/// Idle dots wear `figure_color(index)` (the accent the positioning
/// marker draws the same stroke in) at half alpha; while the spell
/// is a live candidate they light fully with a halo; the last
/// episode's diagnostics paint the verdict instead - green when the
/// assigned stroke stayed inside the corridor, red when it broke it.
fn fingers_area(state: Arc<Mutex<SharedState>>, name: SpellName, fingers: usize) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_width(fingers as i32 * FINGER_DOT_PITCH as i32);
    area.set_content_height(FINGERS_HEIGHT);
    let state_draw = state.clone();
    let name_draw = name.clone();
    area.set_draw_func(move |_area, cr, width, height| {
        let Ok(s) = state_draw.lock() else {
            return;
        };
        let diagnostics = s
            .spell_diagnostics
            .as_ref()
            .filter(|diag| diag.name == name_draw);
        let candidate = s
            .spell_candidates
            .iter()
            .any(|candidate| candidate.name == name_draw);
        let mut target = CairoTarget::new(cr, Size::new(width.max(0) as u32, height.max(0) as u32));
        let center_y = FINGER_DOT_RADIUS + 2.0;
        for index in 0..fingers {
            let center_x = FINGER_DOT_PITCH / 2.0 + index as f64 * FINGER_DOT_PITCH;
            let verdict = diagnostics
                .and_then(|diag| diag.strokes.iter().find(|stroke| stroke.template == index));
            let (color, halo) = if let Some(score) = verdict {
                let corridor = diagnostics
                    .map(|diag| diag.corridor.as_f64())
                    .unwrap_or(0.0);
                if score.score.as_f64() <= corridor {
                    (SceneColor::TouchStable.color(), true)
                } else {
                    (SceneColor::Error.color(), false)
                }
            } else {
                let accent = crate::draw::figure_color((index as u32).into());
                let color = if candidate {
                    accent
                } else {
                    accent.with_alpha(0.4)
                };
                (color, candidate)
            };
            let mut dot = StatusDot::new(
                Circle::new(Vec2::<Pixels>::new(center_x, center_y), FINGER_DOT_RADIUS),
                color,
            );
            if halo {
                dot = dot.with_halo(color.with_alpha(0.3));
            }
            let _ = target.draw_status_dot(dot);
        }
    });
    area
}
