//! Daemon-embedded GTK visualization (`concepts/planned/GUI.md` +
//! WORKSPACE.md Phase 3).
//!
//! Embedded library, not a remote client: the embedding daemon calls
//! [`run_gui`], which runs the engine/device loop on a background
//! thread (in-process, zero-latency event flow) and renders the
//! [`SharedState`] in the GTK main loop. Daemon-mode semantics
//! (interfaces, control commands, recording, calibration) arrive via
//! [`GuiHooks`] so this crate never links the daemon crate.

mod background_alpha;
mod calibration_source;
mod card_layout;
mod contracts;
mod dead_zone_ring;
mod dead_zones_card;
mod device_card;
mod draw;
mod evdev_thread;
mod field_set_row;
mod field_sets_card;
mod filter_card;
mod folded_badge;
mod gui_hooks;
mod gui_mode;
mod gui_options;
mod i18n;
mod info_card;
mod margin_layout;
mod menu_card;
mod metrics_card;
mod parameters_card;
mod passthrough;
mod pattern_style;
mod profiles_card;
mod proxy_options;
mod sankey;
mod scene_palette;
mod seats_card;
mod shared_state;
mod spell_row;
mod spell_training_card;
mod spells_card;
mod touches_card;
mod training_card;
mod visualization_card;

use cairo::Region;
use floating_board::BoundsMode;
use floating_board::CardAnchor;
use floating_board::CardCloseAction;
use floating_board::CardConfig;
use floating_board::CardFoldAnimation;
use floating_board::CardId;
use floating_board::ChromeElement;
use floating_board::ChromeSlot;
use floating_board::ChromeStyle;
use floating_board::DragHandle;
use floating_board::FloatingBoard;
use gtk4::Application;
use gtk4::ApplicationWindow;
use gtk4::CssProvider;
use gtk4::DrawingArea;
use gtk4::EventControllerKey;
use gtk4::EventControllerLegacy;
use gtk4::Overlay;
use gtk4::PropagationPhase;
use gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION;
use gtk4::gdk::Display;
use gtk4::gdk::EventType;
use gtk4::gdk::Key;
use gtk4::gdk::Surface;
use gtk4::glib::ControlFlow;
use gtk4::glib::Propagation;
use gtk4::glib::timeout_add_local;
use gtk4::prelude::*;
use gtk4::style_context_add_provider_for_display;
use gtk4_layer_shell::Edge;
use gtk4_layer_shell::KeyboardMode;
use gtk4_layer_shell::Layer;
use gtk4_layer_shell::LayerShell;
use i18n_embed_fl::fl;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::Size;
use smearor_commons_geometry::Vec2;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tangible_objects_model::DetectionConfig;
use tangible_objects_model::PatternBuf;
use tracing::debug;
use tracing::info;
use tracing::warn;

pub use background_alpha::BackgroundAlpha;
pub use gui_hooks::GuiHooks;
pub use gui_mode::GuiMode;
pub use gui_options::GuiOptions;
pub use i18n::language_loader;
pub use proxy_options::ProxyOptions;
pub use shared_state::DEFAULT_SIGNATURE_HYSTERESIS;
pub use shared_state::SharedState;

/// Content padding shared by every card - the wider chrome frame
/// makes the resize/rotate grips and the quad-finger gestures easier
/// to hit on a touchscreen.
pub(crate) const CARD_CONTENT_PADDING: Pixels = Pixels::new(20.0);

/// The chrome slot list every card shares, modeled on the
/// floating-board demo: the rotate steppers flank the title bar ends
/// (counter-clockwise leading, clockwise trailing), title and window
/// buttons sit inline between them, resize and rotate grips stay
/// corner affordances. `closable` controls the close button - the
/// menu card and the mode-bound training card omit it.
pub(crate) fn card_chrome(closable: bool) -> Vec<ChromeSlot> {
    let mut slots = vec![
        ChromeSlot::inline_start(ChromeElement::RotateCounterClockwise),
        ChromeSlot::inline(ChromeElement::Title),
        ChromeSlot::inline(ChromeElement::Minimize),
    ];
    if closable {
        slots.push(ChromeSlot::inline(ChromeElement::Close));
    }
    slots.extend([
        ChromeSlot::inline_end(ChromeElement::RotateClockwise),
        ChromeSlot::inline(ChromeElement::ResizeGrip),
        ChromeSlot::inline(ChromeElement::RotateGrip),
    ]);
    slots
}

/// Fullscreen GTK visualization with control bar and evdev-driven
/// drawing. `patterns` is pre-loaded by the daemon (`load_patterns`);
/// `visible` carries the initial window state (`--gui` shows by
/// default; `SetGuiVisible` commands toggle afterwards).
pub fn run_gui(
    device_path: String,
    profiles_dir: Option<String>,
    patterns: PatternBuf,
    device_profiles: Option<PathBuf>,
    config: DetectionConfig,
    options: GuiOptions,
    hooks: GuiHooks,
) {
    // libadwaita must initialize before the first adw widget is built -
    // every card renders `ChromeStyle::Adwaita`.
    if let Err(error) = floating_board::adw::init() {
        warn!(%error, "libadwaita init failed - card chrome renders unstyled");
    }

    let state = SharedState::new(&options);

    // Spawn evdev thread - the in-process engine loop.
    let state_clone = state.clone();
    let device_profiles_arc = device_profiles.map(Arc::new);
    let device_path_thread = device_path.clone();
    std::thread::spawn(move || {
        evdev_thread::evdev_thread(
            device_path_thread,
            patterns,
            state_clone,
            config,
            options,
            device_profiles_arc,
            hooks,
        );
    });

    let app = Application::builder()
        .application_id("io.smearor.tangible-objects")
        .build();

    let state_app = state.clone();
    let profiles_dir_app = profiles_dir.clone();
    let device_path_app = device_path.clone();
    let visible_app = options.visible;
    app.connect_activate(move |app| {
        let drawing_area = DrawingArea::new();
        drawing_area.set_hexpand(true);
        drawing_area.set_vexpand(true);

        // The canvas darkening lives in the widget's CSS background
        // layer (`.surface-bg`) - its alpha blends against the
        // transparent window, so the toggle sees the desktop beneath.
        // The cairo draw stays content-only on top of it.
        let bg_provider = CssProvider::new();
        bg_provider.load_from_string(&options.background_alpha.surface_bg_css());
        drawing_area.add_css_class("surface-bg");
        if let Some(display) = Display::default() {
            style_context_add_provider_for_display(
                &display,
                &bg_provider,
                STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let state_draw = state_app.clone();
        drawing_area.set_draw_func(move |_, cr, w, h| {
            draw::draw_scene(cr, Size::new(w, h), &state_draw);
        });

        // Layout: the drawing area fills the window; all controls live
        // on floating cards.
        let overlay = Overlay::new();
        overlay.set_child(Some(&drawing_area));



        // Free-floating cards on top of the surface view
        // (concepts/planned/GUI.md §3): the board stacks a transparent
        // card layer above the overlay; gestures landing outside a
        // card fall through to the canvas.
        let board = FloatingBoard::new(&overlay);
        // Shared open/hidden sets for the dead-zone ring cards - the
        // roster card's row toggles write them, the ring tick reads
        // them to gate card visibility.
        let ring_visibility = dead_zone_ring::RingVisibility::default();
        let info_body = info_card::create_info_card(&state_app);
        // The profiles card's Save button needs the `--profiles`
        // source dir - built before the uniform card loop. The data
        // cards below also build their folded-content count badges.
        let (profiles_body, profiles_badge) = profiles_card::create_profiles_card(
            &state_app,
            profiles_dir_app.clone().map(PathBuf::from),
        );
        let (field_sets_body, field_sets_badge) =
            field_sets_card::create_field_sets_card(&state_app);
        let (spells_body, spells_badge) = spells_card::create_spells_card(&state_app);
        let (seats_body, seats_badge) = seats_card::create_seats_card(&state_app, &board);
        let _ = board.add_card_with_id(
            "info",
            &info_body,
            CardConfig {
                title: Some(fl!(language_loader(), "info-card-title")),
                position: CardAnchor::TopRight,
                anchor_margin: Pixels::new(100.0),
                bounds_mode: BoundsMode::Contained,
                content_padding: CARD_CONTENT_PADDING,
                foldable: true,
                resizable: true,
                rotate_grip: true,
                closable: true,
                close_action: CardCloseAction::Hide,
                unfold_on_click: true,
                drag_handle: DragHandle::WholeCardFolded,
                chrome_style: ChromeStyle::Adwaita,
                chrome: Some(card_chrome(true)),
                ..Default::default()
            },
        );
        for (id, body, title, anchor, folded) in [
            (
                "visualization",
                visualization_card::create_visualization_card(
                    &state_app,
                    &drawing_area,
                    &bg_provider,
                ),
                fl!(language_loader(), "card-visualization-title"),
                CardAnchor::TopLeft,
                None,
            ),
            (
                "filter",
                filter_card::create_filter_card(&state_app),
                fl!(language_loader(), "card-filter-title"),
                CardAnchor::CenterLeft,
                None,
            ),
            (
                "device",
                device_card::create_device_card(&state_app, &device_path_app),
                fl!(language_loader(), "card-device-title"),
                CardAnchor::BottomCenter,
                None,
            ),
            (
                "parameters",
                parameters_card::create_parameters_card(&state_app),
                fl!(language_loader(), "card-parameters-title"),
                CardAnchor::BottomRight,
                None,
            ),
            (
                "touches",
                touches_card::create_touches_card(&state_app),
                fl!(language_loader(), "card-touches-title"),
                CardAnchor::BottomCenter,
                None,
            ),
            (
                "metrics",
                metrics_card::create_metrics_card(&state_app),
                fl!(language_loader(), "card-metrics-title"),
                CardAnchor::CenterRight,
                None,
            ),
            (
                "profiles",
                profiles_body,
                fl!(language_loader(), "card-profiles-title"),
                CardAnchor::CenterRight,
                Some(profiles_badge),
            ),
            (
                "seats",
                seats_body,
                fl!(language_loader(), "card-seats-title"),
                CardAnchor::CenterRight,
                Some(seats_badge),
            ),
            (
                "field-sets",
                field_sets_body,
                fl!(language_loader(), "card-field-sets-title"),
                CardAnchor::TopCenter,
                Some(field_sets_badge),
            ),
            (
                "spells",
                spells_body,
                fl!(language_loader(), "card-spells-title"),
                CardAnchor::TopCenter,
                Some(spells_badge),
            ),
            (
                "dead-zones",
                dead_zones_card::create_dead_zones_card(&state_app, &ring_visibility),
                fl!(language_loader(), "card-dead-zones-title"),
                CardAnchor::BottomLeft,
                None,
            ),
        ] {
            let _ = board.add_card_with_id(
                id,
                &body,
                CardConfig {
                    title: Some(title),
                    position: anchor,
                    anchor_margin: Pixels::new(100.0),
                    bounds_mode: BoundsMode::Contained,
                    content_padding: CARD_CONTENT_PADDING,
                    foldable: true,
                    resizable: true,
                    rotate_grip: true,
                    // X hides the card (not remove) - the menu re-opens it.
                    closable: true,
                    close_action: CardCloseAction::Hide,
                    folded_content: folded.as_ref().map(|badge| badge.clone().upcast()),
                    unfold_on_click: true,
                    drag_handle: DragHandle::WholeCardFolded,
                    chrome_style: ChromeStyle::Adwaita,
                    chrome: Some(card_chrome(true)),
                    ..Default::default()
                },
            );
        }

        // Main-menu card: always-open root listing every other card.
        // Its chrome X is the window close - the card vetoes its own
        // `Hide` back to visible and forwards `SetGuiVisible(false)`
        // (see `menu_card`). Folded, it collapses to a round
        // burger-menu FAB.
        let (menu_body, menu_fab) = menu_card::create_menu_card(&board, &state_app);
        let _ = board.add_card_with_id(
            menu_card::MENU_CARD_ID,
            &menu_body,
            CardConfig {
                title: Some(fl!(language_loader(), "card-menu-title")),
                position: CardAnchor::TopLeft,
                anchor_margin: Pixels::new(100.0),
                bounds_mode: BoundsMode::Contained,
                content_padding: CARD_CONTENT_PADDING,
                foldable: true,
                folded_content: Some(menu_fab.clone().upcast()),
                unfold_on_click: true,
                drag_handle: DragHandle::WholeCardFolded,
                // The menu's signature: the card twirls into its burger
                // FAB (a full turn landing on the same angle); the way
                // back is a quiet shrink-grow, no theatrics.
                fold_animation: CardFoldAnimation::Spin,
                unfold_animation: Some(CardFoldAnimation::Shrink),
                animation_speed_ms: 800,
                resizable: true,
                rotate_grip: true,
                closable: true,
                close_action: CardCloseAction::Hide,
                chrome_style: ChromeStyle::Adwaita,
                chrome: Some(card_chrome(true)),
                ..Default::default()
            },
        );

        // Card layout: restore `gui-cards.toml` (or arrange the
        // default side-by-side), persist on geometry changes.
        let layout = card_layout::load_layout();
        // The training card exists only in training mode - its saved
        // placement (if any) seeds the add/remove watcher.
        let training_placement = layout.as_ref().and_then(|layout| {
            layout
                .cards
                .iter()
                .find(|card| card.id == CardId::new("training"))
                .cloned()
        });
        let spell_training_placement = layout.as_ref().and_then(|layout| {
            layout
                .cards
                .iter()
                .find(|card| card.id == CardId::new("spell-training"))
                .cloned()
        });
        card_layout::wire_layout(&board, layout);
        training_card::wire_training_card(
            &board,
            &state_app,
            &profiles_dir_app,
            training_placement,
        );
        spell_training_card::wire_spell_training_card(&board, &state_app, spell_training_placement);
        // Dead-zone ring menus: one `Annulus` card pinned around every
        // registered zone - zone-bound chrome, synced by the module's
        // own tick. Cards start hidden; the visualization card's
        // dead-zones switch or a roster row toggle opens them.
        dead_zone_ring::spawn_dead_zone_rings(&board, &state_app, ring_visibility);

        // Initially only the menu is open (GUI.md): every other card
        // starts hidden and is opened via the menu's toggle list.
        for card in board.cards() {
            if card.id() != CardId::new(menu_card::MENU_CARD_ID) {
                let _ = board.set_card_visible(&card.id(), false);
            }
        }

        // Workaround for floating-board <= `beae534`: a card's
        // silhouette stage does not expand vertically. Folded, the
        // hidden content collapses the stage's measure to zero, so
        // the stage sits 0 px high at the top of the pinned card and
        // the centered folded pane overflows the card's top edge -
        // the upper half of the FAB clips away. Expanding the stage
        // fills the card box and centers the pane correctly. Drop
        // this pass once the dep carries the upstream fix
        // (`stage.set_vexpand(true)` in `imp/card.rs`).
        for card in board.cards() {
            let mut child = card.first_child();
            while let Some(widget) = child {
                if widget.type_().name() == "FloatingBoardSilhouetteStage" {
                    widget.set_vexpand(true);
                    break;
                }
                child = widget.next_sibling();
            }
        }

        // Touch passthrough: input reaches the cards; everything else
        // falls through to the desktop. The uploaded-region cell is
        // shared with the surface contract backend so
        // `ClickThroughRegion` reports what the surface actually got.
        let last_applied = Rc::new(RefCell::new(Option::<(
            Region,
            Surface,
        )>::None));
        passthrough::wire_passthrough(&board, &state_app, last_applied.clone());

        let window = ApplicationWindow::builder()
            .application(app)
            .title(fl!(language_loader(), "window-title"))
            .default_width(1600)
            .default_height(1200)
            .child(&board)
            .build();

        // Input-region probe: a capture-phase legacy controller counts
        // every touch down the surface receives. The diagnostics merge
        // the counter so a dead card splits into "event never arrived"
        // (applied region wrong) vs "arrived but eaten" (gesture claim).
        let state_probe = state_app.clone();
        let window_probe = window.downgrade();
        let probe = EventControllerLegacy::new();
        probe.set_propagation_phase(PropagationPhase::Capture);
        probe.connect_event(move |_, event| {
            let event_type = event.event_type();
            if let Ok(mut s) = state_probe.lock() {
                *s.event_counts.entry(format!("{event_type:?}")).or_insert(0) += 1;
                if matches!(event_type, EventType::TouchBegin | EventType::ButtonPress) {
                    let (x, y) = event.position().unwrap_or_default();
                    s.last_event_position = Some(Vec2::<Pixels>::new(x, y));
                }
            }
            if matches!(event_type, EventType::TouchBegin | EventType::ButtonPress)
                && let Some(window) = window_probe.upgrade()
            {
                let (x, y) = event.position().unwrap_or_default();
                let picked = window.pick(
                    x,
                    y,
                    gtk4::PickFlags::DEFAULT | gtk4::PickFlags::INSENSITIVE,
                );
                let mut ancestry = Vec::new();
                let mut current = picked.clone();
                while let Some(widget) = current {
                    ancestry.push(format!(
                        "{}(mapped:{},sensitive:{},can_target:{})",
                        widget.type_().name(),
                        widget.is_mapped(),
                        widget.is_sensitive(),
                        widget.can_target()
                    ));
                    current = widget.parent();
                }
                debug!(
                    event = ?event_type,
                    x,
                    y,
                    picked = ?picked.map(|w| w.type_().name().to_string()),
                    ancestry = %ancestry.join(" <- "),
                    "pick diagnostic"
                );
            }
            Propagation::Proceed
        });
        window.add_controller(probe);

        // `--touch-passthrough` puts the window into the layer-shell
        // Overlay layer: a toplevel loses stacking when the
        // through-click focuses the window beneath (GNOME), and GTK4
        // has no `keep_above`. Must run before `present`; runtime
        // toggles only adjust the input region. `init_layer_shell`
        // degrades to a regular toplevel when the protocol is missing
        // - logging makes the fallback visible on remote machines.
        if options.touch_passthrough {
            if gtk4_layer_shell::is_supported() {
                info!("layer-shell overlay enabled (touch passthrough)");
            } else {
                warn!("layer-shell not supported - window stays a regular toplevel");
            }

            window.init_layer_shell();
            window.set_layer(Layer::Overlay);
            window.set_anchor(Edge::Top, true);
            window.set_anchor(Edge::Bottom, true);
            window.set_anchor(Edge::Left, true);
            window.set_anchor(Edge::Right, true);
            // -1 = ignore other layer surfaces' exclusive zones - the
            // surface spans edge-to-edge over bars/docks reserved by
            // other apps (e.g. waybar on the same Overlay layer).
            window.set_exclusive_zone(-1);
            // Stable namespace so compositor rules can match the
            // surface (e.g. Hyprland `layerrule`).
            window.set_namespace(Some("tangible-objects"));
            window.set_keyboard_mode(KeyboardMode::None);
        }

        // Window background transparent so the canvas fill's alpha
        // (`background_alpha` toggle) actually shows the desktop
        // beneath - the theme paints the window background opaque by
        // default, covering the translucent cairo fill. Only the
        // window *background* is cleared; contents stay opaque.
        let provider = CssProvider::new();
        // `.round-button` turns the menu card's folded-content FAB into
        // a circle (same recipe as the floating-board demo). `.badge-fab`
        // is the thumb-sized variant for count badges: translucent
        // enough to keep the table scene readable underneath.
        provider.load_from_string(
            "window { background-color: transparent; } \
             .round-button { border-radius: 50%; min-width: 46px; min-height: 46px; padding: 0; border: 1px solid alpha(@theme_fg_color, 0.8); background-color: alpha(@theme_bg_color, 0.5); } \
             .badge-fab { border-radius: 50%; min-width: 92px; min-height: 92px; padding: 0; \
             border: 2px solid alpha(@theme_fg_color, 0.8); background-color: alpha(@theme_bg_color, 0.5); } \
             .menu-group-header { font-size: 0.8em; font-weight: bold; opacity: 0.65; margin-top: 10px; margin-bottom: 2px; } \
             .menu-group-header:first-child { margin-top: 0; } \
             .menu-badge { border-radius: 50%; min-width: 22px; min-height: 22px; padding: 0; \
             font-size: 0.75em; font-weight: bold; \
             border: 1px solid alpha(@theme_fg_color, 0.6); background-color: alpha(@theme_bg_color, 0.5); }",
        );
        if let Some(display) = Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        // Contract surface: `io.smearor.Surface1` on the daemon's
        // shared state - env overrides apply at install, the 33 ms
        // tick polls the diff. Keep-alive lives in the tick closure.
        let contracts = contracts::install(
            app.dbus_connection().as_ref(),
            state_app.clone(),
            last_applied,
        );

        window.fullscreen();
        window.set_visible(visible_app);

        // Canvas redraw ~30fps + visibility sync (SetGuiVisible):
        // repaint only when the painted scene actually changed (plus
        // the spell-match flash while it fades) - an idle table must
        // not burn a fullscreen repaint on every tick. The hot
        // channels compare each tick; the `Debug`-formatted cold
        // fields only every 4th (the overlay state they cover
        // tolerates a sub-second repaint lag).
        let state_tick = state_app.clone();
        let da_tick = drawing_area.clone();
        let win_tick = window.clone();
        let mut last_hot = 0u64;
        let mut last_cold = 0u64;
        let mut ticks = 0u64;
        timeout_add_local(Duration::from_millis(33), move || {
            ticks = ticks.wrapping_add(1);
            contracts.poll();
            let (visible, hot, cold, flash) = state_tick
                .lock()
                .map(|s| {
                    (
                        s.visible,
                        s.hot_signature(),
                        ticks.is_multiple_of(4).then(|| s.cold_signature()),
                        s.spell_flash_active(),
                    )
                })
                .unwrap_or_default();
            if win_tick.is_visible() != visible {
                win_tick.set_visible(visible);
            }
            let mut changed = hot != last_hot;
            last_hot = hot;
            if let Some(cold) = cold {
                changed = changed || cold != last_cold;
                last_cold = cold;
            }
            if flash || changed {
                da_tick.queue_draw();
            }
            ControlFlow::Continue
        });

        // Escape exits fullscreen.
        let key_controller = EventControllerKey::new();
        key_controller.connect_key_pressed(|_, keyval, _, _| {
            if keyval == Key::Escape {
                std::process::exit(0);
            }
            Propagation::Proceed
        });
        window.add_controller(key_controller);
    });

    // `run()` would hand `std::env::args` to `g_application_run` - GTK
    // would reject daemon flags like `--gui`/`--device` as unknown
    // options ("Unbekannte Option"), so only argv[0] is passed.
    app.run_with_args(&["tangible-objects"]);
}
