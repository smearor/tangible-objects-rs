//! The main-menu card - the always-open root card whose toggle list
//! opens and closes the other cards on the board (GUI.md). Its Arrange
//! action tidies the visible cards via [`crate::card_layout::arrange_strategy`];
//! folded, the card collapses to a round burger-menu FAB.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use floating_board::BoardError;
use floating_board::CardId;
use floating_board::FloatingBoard;
use floating_board::ScaleFactor;
use gtk4::Align;
use gtk4::Box as GtkBox;
use gtk4::Button;
use gtk4::Image;
use gtk4::Label;
use gtk4::Orientation;
use gtk4::ToggleButton;
use gtk4::glib::ControlFlow;
use gtk4::prelude::*;
use i18n_embed_fl::fl;
use smearor_commons_layout::LayoutError;
use tangible_objects_model::FilterMode;
use tangible_objects_runtime::ControlCommand;
use tracing::warn;

use crate::calibration_source::CalibrationSource;
use crate::card_layout::arrange_strategy;
use crate::language_loader;
use crate::shared_state::SharedState;
use crate::shared_state::send_command;

/// The menu card's own id - it is skipped in its toggle list so it can
/// never close itself.
pub(crate) const MENU_CARD_ID: &str = "menu";

/// Menu groups: card ids grouped by task - live monitoring ("view"),
/// content definitions, surface/device setup, mode-bound training.
/// Group order is fixed; cards keep board order within their group.
/// Ids not listed here append to a trailing fallback group so future
/// cards can never silently vanish from the menu.
const MENU_GROUPS: &[(&str, &[&str])] = &[
    (
        "menu-group-view",
        &["visualization", "info", "touches", "metrics"],
    ),
    (
        "menu-group-content",
        &["profiles", "seats", "field-sets", "dead-zones", "spells"],
    ),
    ("menu-group-setup", &["device", "filter", "parameters"]),
    ("menu-group-training", &["training", "spell-training"]),
];

/// Card ids whose menu toggle carries a live badge on its trailing
/// edge - a count or a mode letter refreshed by the badge tick.
const BADGED_CARDS: &[&str] = &[
    "touches",
    "dead-zones",
    "field-sets",
    "profiles",
    "seats",
    "spells",
    "device",
    "filter",
];

/// The badge text for a [`BADGED_CARDS`] menu entry: live counts for
/// the data cards, a calibration-source letter for the device card
/// and a mode letter for the filter card. The letters abbreviate the
/// English names - `gUarded` takes "U" to stay distinct from `Gated`.
fn badge_text(state: &SharedState, card_id: &str) -> String {
    match card_id {
        "touches" => state.touches.len().to_string(),
        "dead-zones" => state.dead_zones.len().to_string(),
        "field-sets" => state.field_sets.len().to_string(),
        "profiles" => state.profiles.len().to_string(),
        "seats" => state.seat_sessions.len().to_string(),
        "spells" => state.spells.len().to_string(),
        "device" => match state.calibration_source {
            Some(CalibrationSource::Device) => "D",
            Some(CalibrationSource::Profile) => "P",
            None => "–",
        }
        .to_string(),
        "filter" => match state.filter_mode {
            FilterMode::Off => "O",
            FilterMode::Immediate => "I",
            FilterMode::Gated => "G",
            FilterMode::Guarded => "U",
            FilterMode::TangiblesOnly => "T",
        }
        .to_string(),
        _ => String::new(),
    }
}

/// Builds the menu-card content (toggle list plus Arrange action) and
/// its folded-content FAB. The list rebuilds on
/// `card-added`/`card-removed` (the training card joins and leaves
/// with the mode), toggle states re-sync on `card-visibility-changed`
/// (a card closed via its X button unchecks its menu entry). The FAB
/// is display-only - the card's `unfold_on_click` unfolds it on tap
/// and `WholeCardFolded` drags it (a real `Button` would claim the
/// press and break both).
///
/// The menu card itself is unclosable in board terms - its chrome X
/// is wired as the window close instead (see the
/// `card-visibility-changed` veto below).
pub(crate) fn create_menu_card(
    board: &FloatingBoard,
    state: &Arc<Mutex<SharedState>>,
) -> (GtkBox, GtkBox) {
    let outer = GtkBox::new(Orientation::Vertical, 6);
    let body = GtkBox::new(Orientation::Vertical, 4);
    let toggles: Rc<RefCell<Vec<(CardId, ToggleButton)>>> = Rc::new(RefCell::new(Vec::new()));
    let badges: Rc<RefCell<Vec<(CardId, Label)>>> = Rc::new(RefCell::new(Vec::new()));

    let rebuild = {
        let board = board.clone();
        let toggles = toggles.clone();
        let badges = badges.clone();
        let body = body.clone();
        Rc::new(move || {
            while let Some(child) = body.first_child() {
                body.remove(&child);
            }
            let mut toggles = toggles.borrow_mut();
            toggles.clear();
            let mut badges = badges.borrow_mut();
            badges.clear();
            let mut append_toggle = |card: &floating_board::Card| {
                let id = card.id();
                let button = ToggleButton::new();
                // Badged entries carry a round live counter on the
                // toggle's trailing edge (`.menu-badge`) - the badge
                // tick fills the text.
                if BADGED_CARDS.contains(&id.as_str()) {
                    let row = GtkBox::new(Orientation::Horizontal, 6);
                    let label = Label::new(Some(&card.title()));
                    label.set_hexpand(true);
                    row.append(&label);
                    let badge = Label::new(None);
                    badge.add_css_class("menu-badge");
                    row.append(&badge);
                    button.set_child(Some(&row));
                    badges.push((id.clone(), badge));
                } else {
                    button.set_label(&card.title());
                }
                button.set_active(board.is_card_visible(&id).unwrap_or(true));
                let board_click = board.clone();
                let id_click = id.clone();
                button.connect_toggled(move |button| {
                    let _ = board_click.set_card_visible(&id_click, button.is_active());
                });
                body.append(&button);
                toggles.push((id, button));
            };
            let append_header = |label_key: &str| {
                let header = Label::new(Some(&language_loader().get(label_key)));
                header.add_css_class("menu-group-header");
                header.set_halign(Align::Start);
                body.append(&header);
            };
            let cards = board.cards();
            for (label_key, ids) in MENU_GROUPS {
                let members: Vec<_> = cards
                    .iter()
                    .filter(|card| ids.contains(&card.id().as_str()))
                    .collect();
                if members.is_empty() {
                    continue;
                }
                append_header(label_key);
                for card in members {
                    append_toggle(card);
                }
            }
            // Cards without a group assignment (new ids) never
            // silently vanish - they land in a fallback section.
            let listed: Vec<&str> = MENU_GROUPS
                .iter()
                .flat_map(|(_, ids)| ids.iter().copied())
                .collect();
            let leftovers: Vec<_> = cards
                .iter()
                .filter(|card| {
                    card.id() != CardId::new(MENU_CARD_ID) && !listed.contains(&card.id().as_str())
                })
                .collect();
            if !leftovers.is_empty() {
                append_header("menu-group-other");
                for card in leftovers {
                    append_toggle(card);
                }
            }
        })
    };

    rebuild();

    // Badge tick: refresh the counters and the filter-mode letter at
    // 10 Hz - same cadence the data cards use for their own updates.
    let badges_tick = badges.clone();
    let state_badges = state.clone();
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        let s = match state_badges.lock() {
            Ok(s) => s,
            Err(_) => return ControlFlow::Continue,
        };
        for (id, badge) in badges_tick.borrow().iter() {
            let text = badge_text(&s, id.as_str());
            if badge.label() != text {
                badge.set_label(&text);
            }
        }
        ControlFlow::Continue
    });

    // A card added or removed later (training mode) rebuilds the list.
    let rebuild_added = rebuild.clone();
    board.connect_local("card-added", false, move |_| {
        rebuild_added();
        None
    });
    let rebuild_removed = rebuild.clone();
    board.connect_local("card-removed", false, move |_| {
        rebuild_removed();
        None
    });

    // A card hidden or shown outside the menu (its X button) keeps the
    // toggles truthful - the re-fired `connect_toggled` is a no-op
    // because the board already holds the target visibility.
    let toggles_sync = toggles;
    let board_sync = board.clone();
    board.connect_local("card-visibility-changed", false, move |args| {
        if let Ok(card) = args[1].get::<floating_board::Card>() {
            let id = card.id();
            let visible = board_sync.is_card_visible(&id).unwrap_or(true);
            if let Some((_, button)) = toggles_sync
                .borrow()
                .iter()
                .find(|(toggle_id, _)| *toggle_id == id)
                && button.is_active() != visible
            {
                button.set_active(visible);
            }
        }
        None
    });

    // The menu card's chrome X is the window close: floating-board
    // only knows card-level `Hide`, so a menu-card hide is vetoed back
    // to visible and forwarded as `SetGuiVisible(false)` through the
    // runtime's command channel - the daemon (device loop, proxy,
    // interfaces) keeps running and any interface can re-show the
    // window. Routing through the command keeps the interface-visible
    // `guiVisible` state truthful; a direct `window.set_visible(false)`
    // would be undone by the next runtime->state sync tick.
    let board_menu = board.clone();
    let state_menu = state.clone();
    board.connect_local("card-visibility-changed", false, move |args| {
        if let Ok(card) = args[1].get::<floating_board::Card>()
            && card.id() == CardId::new(MENU_CARD_ID)
            && !board_menu.is_card_visible(&card.id()).unwrap_or(true)
        {
            let _ = board_menu.set_card_visible(&card.id(), true);
            send_command(&state_menu, ControlCommand::SetGuiVisible(false));
        }
        None
    });

    // Arrange: resets the arranged cards to the default scale and
    // flows the visible cards into tidy rows (animated) - a
    // `DoesNotFit` report leaves the board untouched. Position-anchored
    // cards (dead-zone rings, seat positioning rings) are excluded: their
    // spot derives from the domain object and the next sync tick would
    // undo the arrangement anyway.
    let arrange = Button::with_label(&fl!(language_loader(), "menu-arrange"));
    let board_arrange = board.clone();
    arrange.connect_clicked(move |_| {
        let ids: Vec<CardId> = board_arrange
            .cards()
            .iter()
            .map(|card| card.id())
            .filter(|id| {
                // The `Some` path does not pre-filter by visibility
                // (unlike `None`) - mirror it here so hidden cards
                // keep their spot.
                board_arrange.is_card_visible(id).unwrap_or(false)
                    && !id
                        .as_str()
                        .starts_with(crate::dead_zone_ring::RING_ID_PREFIX)
                    && !id
                        .as_str()
                        .starts_with(crate::seats_card::POSITIONING_ID_PREFIX)
            })
            .collect();
        // `apply_layout` preserves each card's scale - walk the scale
        // down from the 1.0 default until the shrunk footprints fit
        // (`DoesNotFit` retries), floored at 0.5, the default
        // `ScaleBounds` lower edge.
        let strategy = arrange_strategy();
        for scale in [1.0, 0.9, 0.8, 0.7, 0.6, 0.5] {
            for id in &ids {
                if let Ok(card) = board_arrange.card(id) {
                    card.set_scale(ScaleFactor::new(scale));
                }
            }
            match board_arrange.apply_layout(&strategy, Some(&ids), true) {
                Ok(()) => break,
                Err(BoardError::Layout(LayoutError::DoesNotFit { .. })) if scale > 0.5 => continue,
                Err(error) => {
                    warn!(%error, "card arrangement does not fit");
                    break;
                }
            }
        }
    });

    outer.append(&body);
    outer.append(&arrange);

    // The folded content: a round burger-menu FAB. Display-only, so
    // no child gesture competes with the card's unfold tap and drag.
    // The explicit size request pins the folded card's measure - the
    // holder's natural size must not shrink to the icon's 16px.
    let fab = GtkBox::new(Orientation::Vertical, 0);
    fab.add_css_class("round-button");
    fab.set_size_request(46, 46);
    fab.set_halign(Align::Center);
    fab.set_valign(Align::Center);
    fab.set_tooltip_text(Some(&fl!(language_loader(), "card-menu-title")));
    let icon = Image::from_icon_name("open-menu-symbolic");
    icon.set_hexpand(true);
    icon.set_vexpand(true);
    fab.append(&icon);

    (outer, fab)
}
