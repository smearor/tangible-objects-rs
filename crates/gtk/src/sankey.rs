//! The pipeline Sankey pane of the touches card - live per-frame
//! contact attribution as node bars plus Bezier ribbons, drawn via
//! `smearor-commons-drawing`'s [`DrawDiagramOps::draw_sankey`]
//! (PIPELINE_SANKEY_DIAGRAM.md). Per-frame counts jitter at frame
//! rate, so every flow runs through an asymmetric EMA (fast attack,
//! slow release) before it reaches the spec.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::DrawingArea;
use gtk4::prelude::*;
use i18n_embed_fl::fl;
use smearor_commons_drawing::CairoTarget;
use smearor_commons_drawing::DrawDiagramOps;
use smearor_commons_drawing::DrawTextOps;
use smearor_commons_drawing::Sankey;
use smearor_commons_drawing::SankeyColumn;
use smearor_commons_drawing::SankeyEdge;
use smearor_commons_drawing::SankeyFlow;
use smearor_commons_drawing::SankeyNode;
use smearor_commons_drawing::SankeyNodeIndex;
use smearor_commons_geometry::Pixels;
use smearor_commons_geometry::Rect;
use smearor_commons_geometry::Size;
use smearor_commons_geometry::Vec2;

use crate::language_loader;
use crate::scene_palette::SceneColor;
use crate::shared_state::SharedState;

/// Drawing area height in px - the width follows `hexpand`.
const SANKEY_HEIGHT: i32 = 140;
/// Node bar width in px.
const NODE_WIDTH: f64 = 10.0;
/// Vertical gap between stacked nodes of one column (px).
const NODE_GAP: f64 = 6.0;
/// Ribbon fill alpha - translucent so stacked flows stay readable.
const EDGE_ALPHA: f64 = 0.45;
/// Node label font size (px).
const LABEL_SIZE: f32 = 11.0;
/// Minimum baseline-to-baseline distance of stacked same-column
/// labels (px) - dead flows collapse their nodes to zero height,
/// and without the pitch their labels overlap on one line.
const LABEL_PITCH: f64 = 14.0;
/// Minimum column pitch in px - the floor the label-sized gaps
/// can't shrink below even when every label is missing.
const MIN_PITCH: f64 = 48.0;
/// EMA weight toward a rising target - spikes show immediately.
const EMA_ATTACK: f64 = 0.30;
/// EMA weight toward a falling target - flows fade gracefully.
const EMA_RELEASE: f64 = 0.08;
/// Smoothed flow below which the pane hides entirely.
const HIDE_THRESHOLD: f64 = 0.05;

/// The eleven pipeline flows the diagram displays - raw per-frame
/// counts on construction, EMA-smoothed while held by the pane.
/// EMA is linear, so the conservation `input = edge + dead +
/// surviving` and `surviving = figures + field + field_direct +
/// gesture + cards + forwarded` survives smoothing without extra work.
#[derive(Default)]
pub(crate) struct Flows {
    /// Contacts on the input at frame start.
    input: f64,
    /// Edge-margin ghosts filtered out.
    edge: f64,
    /// Dead-zone-suppressed contacts.
    dead: f64,
    /// Post-filter contact set.
    surviving: f64,
    /// Contacts claimed by pattern matches (exact + partial).
    figures: f64,
    /// Contacts in `suppress`-enabled fields.
    field: f64,
    /// Contacts in `passthrough`-policy fields - they reach the OS
    /// unfiltered, attributed separately from the free remainder.
    field_direct: f64,
    /// Contacts withheld by an armed/consumed gesture.
    gesture: f64,
    /// Contacts inside a visible card's footprint - GUI
    /// interactions, consumed by the GUI itself.
    cards: f64,
    /// Remainder forwarded to the virtual device / desktop.
    forwarded: f64,
    /// Figure pins of complete matches.
    exact: f64,
    /// Figure pins of partial-spawn matches.
    partial: f64,
}

impl Flows {
    /// The disjoint per-frame partition of `s` - card contacts are
    /// GUI interactions first, then matched claims win over fields
    /// and gestures; the forwarded edge keeps whatever is left
    /// (clamped: cross-frame slot accounting skews small).
    fn from_state(s: &SharedState) -> Self {
        let input = f64::from(s.incoming_contacts.as_u32());
        let edge = f64::from(s.edge_filtered.as_u32());
        let dead = f64::from(s.dead_zone_filtered.as_u32());
        let surviving = s.touches.len() as f64;
        // `all_indices` counts matched pins (`touch_indices`) plus
        // missing-pin completion claims; pins inside a card stay
        // with the card sink - a tap is a GUI interaction.
        let mut exact = 0.0;
        let mut partial = 0.0;
        for pattern_match in &s.matches {
            let pins = pattern_match
                .all_indices()
                .filter(|index| {
                    s.touches
                        .get(*index)
                        .map(|touch| !s.is_card_contact(touch))
                        .unwrap_or(false)
                })
                .count() as f64;
            if pattern_match.is_partial() {
                partial += pins;
            } else {
                exact += pins;
            }
        }
        let figures = exact + partial;
        let field = f64::from(s.field_suppressed.as_u32());
        let field_direct = f64::from(s.field_passthrough.as_u32());
        let gesture = s.gesture_slots.union(&s.consumed_slots.0).count() as f64;
        let cards = s
            .touches
            .iter()
            .filter(|touch| s.is_card_contact(touch))
            .count() as f64;
        let forwarded = (surviving - figures - field - field_direct - gesture - cards).max(0.0);
        Self {
            input,
            edge,
            dead,
            surviving,
            figures,
            field,
            field_direct,
            gesture,
            cards,
            forwarded,
            exact,
            partial,
        }
    }

    /// One EMA step toward `raw` on every flow - the tick calls this
    /// at 100 ms, giving a ~0.7 s attack and ~4 s release window.
    fn update(&mut self, raw: &Flows) {
        self.input = ema(self.input, raw.input);
        self.edge = ema(self.edge, raw.edge);
        self.dead = ema(self.dead, raw.dead);
        self.surviving = ema(self.surviving, raw.surviving);
        self.figures = ema(self.figures, raw.figures);
        self.field = ema(self.field, raw.field);
        self.field_direct = ema(self.field_direct, raw.field_direct);
        self.gesture = ema(self.gesture, raw.gesture);
        self.cards = ema(self.cards, raw.cards);
        self.forwarded = ema(self.forwarded, raw.forwarded);
        self.exact = ema(self.exact, raw.exact);
        self.partial = ema(self.partial, raw.partial);
    }

    /// Whether any smoothed flow is alive - the pane hides at zero
    /// so an idle board does not render an empty rectangle.
    fn active(&self) -> bool {
        self.input > HIDE_THRESHOLD
    }
}

/// Asymmetric exponential moving average: `target` above the
/// smoothed value attacks fast, below it releases slowly.
fn ema(smoothed: f64, target: f64) -> f64 {
    let alpha = if target > smoothed {
        EMA_ATTACK
    } else {
        EMA_RELEASE
    };
    smoothed + (target - smoothed) * alpha
}

/// Builds the Sankey drawing area plus its smoothing cell - the
/// touches card's tick feeds [`Flows::from_state`] into
/// [`Flows::update`] on `flows` via [`feed_sankey`].
/// The draw func reads only `flows`, so frame-time and draw-time
/// can drift without tearing.
pub(crate) fn sankey_area() -> (DrawingArea, Rc<RefCell<Flows>>) {
    let flows = Rc::new(RefCell::new(Flows::default()));
    let labels = [
        fl!(language_loader(), "sankey-input"),
        fl!(language_loader(), "sankey-edge-ghosts"),
        fl!(language_loader(), "sankey-dead-zones"),
        fl!(language_loader(), "sankey-surviving"),
        fl!(language_loader(), "sankey-figures"),
        fl!(language_loader(), "sankey-field"),
        fl!(language_loader(), "sankey-field-direct"),
        fl!(language_loader(), "sankey-spells"),
        fl!(language_loader(), "sankey-forwarded"),
        fl!(language_loader(), "sankey-cards"),
        fl!(language_loader(), "sankey-exact"),
        fl!(language_loader(), "sankey-partial"),
    ];
    let area = DrawingArea::new();
    area.set_content_height(SANKEY_HEIGHT);
    area.set_hexpand(true);
    let flows_draw = flows.clone();
    area.set_draw_func(move |area, cr, width, height| {
        let flows = flows_draw.borrow();
        let nodes = [
            SankeyNode {
                column: SankeyColumn::new(0),
                value: SankeyFlow::new(flows.input),
                color: SceneColor::TouchDim.color(),
                label: Some(labels[0].as_str()),
            },
            SankeyNode {
                column: SankeyColumn::new(1),
                value: SankeyFlow::new(flows.edge),
                color: SceneColor::EdgeMargin.color(),
                label: Some(labels[1].as_str()),
            },
            SankeyNode {
                column: SankeyColumn::new(1),
                value: SankeyFlow::new(flows.dead),
                color: SceneColor::DeadZone.color(),
                label: Some(labels[2].as_str()),
            },
            SankeyNode {
                column: SankeyColumn::new(1),
                value: SankeyFlow::new(flows.surviving),
                color: SceneColor::TouchStable.color(),
                label: Some(labels[3].as_str()),
            },
            SankeyNode {
                column: SankeyColumn::new(2),
                value: SankeyFlow::new(flows.figures),
                color: SceneColor::White.color(),
                label: Some(labels[4].as_str()),
            },
            SankeyNode {
                column: SankeyColumn::new(2),
                value: SankeyFlow::new(flows.field),
                color: SceneColor::Field.color(),
                label: Some(labels[5].as_str()),
            },
            SankeyNode {
                column: SankeyColumn::new(2),
                value: SankeyFlow::new(flows.field_direct),
                color: SceneColor::PassthroughField.color(),
                label: Some(labels[6].as_str()),
            },
            SankeyNode {
                column: SankeyColumn::new(2),
                value: SankeyFlow::new(flows.gesture),
                color: SceneColor::TouchLine.color(),
                label: Some(labels[7].as_str()),
            },
            SankeyNode {
                column: SankeyColumn::new(2),
                value: SankeyFlow::new(flows.forwarded),
                color: SceneColor::EmptyState.color(),
                label: Some(labels[8].as_str()),
            },
            SankeyNode {
                column: SankeyColumn::new(2),
                value: SankeyFlow::new(flows.cards),
                color: SceneColor::Notice.color(),
                label: Some(labels[9].as_str()),
            },
            SankeyNode {
                column: SankeyColumn::new(3),
                value: SankeyFlow::new(flows.exact),
                color: SceneColor::White.color(),
                label: Some(labels[10].as_str()),
            },
            SankeyNode {
                column: SankeyColumn::new(3),
                value: SankeyFlow::new(flows.partial),
                color: SceneColor::Seat.color(),
                label: Some(labels[11].as_str()),
            },
        ];
        let edges = [
            SankeyEdge {
                from: SankeyNodeIndex::new(0),
                to: SankeyNodeIndex::new(1),
                value: SankeyFlow::new(flows.edge),
                color: None,
            },
            SankeyEdge {
                from: SankeyNodeIndex::new(0),
                to: SankeyNodeIndex::new(2),
                value: SankeyFlow::new(flows.dead),
                color: None,
            },
            SankeyEdge {
                from: SankeyNodeIndex::new(0),
                to: SankeyNodeIndex::new(3),
                value: SankeyFlow::new(flows.surviving),
                color: None,
            },
            SankeyEdge {
                from: SankeyNodeIndex::new(3),
                to: SankeyNodeIndex::new(4),
                value: SankeyFlow::new(flows.figures),
                color: None,
            },
            SankeyEdge {
                from: SankeyNodeIndex::new(3),
                to: SankeyNodeIndex::new(5),
                value: SankeyFlow::new(flows.field),
                color: None,
            },
            SankeyEdge {
                from: SankeyNodeIndex::new(3),
                to: SankeyNodeIndex::new(6),
                value: SankeyFlow::new(flows.field_direct),
                color: None,
            },
            SankeyEdge {
                from: SankeyNodeIndex::new(3),
                to: SankeyNodeIndex::new(7),
                value: SankeyFlow::new(flows.gesture),
                color: None,
            },
            SankeyEdge {
                from: SankeyNodeIndex::new(3),
                to: SankeyNodeIndex::new(8),
                value: SankeyFlow::new(flows.forwarded),
                color: None,
            },
            SankeyEdge {
                from: SankeyNodeIndex::new(3),
                to: SankeyNodeIndex::new(9),
                value: SankeyFlow::new(flows.cards),
                color: None,
            },
            SankeyEdge {
                from: SankeyNodeIndex::new(4),
                to: SankeyNodeIndex::new(10),
                value: SankeyFlow::new(flows.exact),
                color: None,
            },
            SankeyEdge {
                from: SankeyNodeIndex::new(4),
                to: SankeyNodeIndex::new(11),
                value: SankeyFlow::new(flows.partial),
                color: None,
            },
        ];
        let mut target = CairoTarget::new(cr, Size::new(width.max(0) as u32, height.max(0) as u32));
        let font_size = Pixels::new(LABEL_SIZE);
        // The column gaps host the labels, so the diagram is sized
        // around them instead of abbreviating: every gap gets its
        // column's widest label plus margins, and the last column's
        // labels draw past the bar into a right margin the bounds
        // leave free. `set_content_width` requests the total - the
        // card's hexpand grows it, and `fit_label` below stays the
        // fallback when the allocation comes out tighter.
        let column_count = sankey_column_count(&nodes).max(1);
        let last_column = column_count.saturating_sub(1);
        let mut label_widths = vec![0.0_f64; column_count];
        for node in &nodes {
            if let Some(label) = node.label
                && let Ok(extent) = target.text_extent(None, label, font_size)
            {
                let widest = &mut label_widths[node.column.as_usize()];
                *widest = widest.max(extent.x);
            }
        }
        // A gap hosts one column's labels only: the widest label
        // plus margins plus the next bar become the minimum column
        // pitch. The last column's labels draw into `right_margin`
        // right of its bar instead.
        let min_pitch = label_widths[..last_column]
            .iter()
            .map(|widest| widest + NODE_WIDTH + 2.0 * NODE_GAP)
            .fold(MIN_PITCH, f64::max);
        let right_margin = label_widths[last_column] + 2.0 * NODE_GAP;
        let wanted = last_column as f64 * min_pitch + NODE_WIDTH + right_margin;
        area.set_content_width(wanted.ceil() as i32);
        let sankey = Sankey::new(
            Rect::new(
                Vec2::<Pixels>::ZERO,
                Vec2::<Pixels>::new(
                    (f64::from(width) - right_margin).max(MIN_PITCH),
                    f64::from(height),
                ),
            ),
            Pixels::new(NODE_WIDTH),
            Pixels::new(NODE_GAP),
            EDGE_ALPHA,
            &nodes,
            &edges,
        );
        let _ = target.draw_sankey(sankey);
        // Labels run a second pass, all left-aligned right of their
        // bar (the last column's text flows into the right margin).
        // `draw_sankey`'s own label pass centers each label on its
        // bar, so dead flows (zero-height bars) stack same-column
        // labels on one line - enforce a minimum baseline pitch per
        // column instead (`nodes` arrive in stacking order, so a
        // forward pass suffices) and clamp the baselines into the
        // bounds. `fit_label` ellipsizes only when the allocated
        // width ends up below the request.
        let mut baselines = vec![f64::NEG_INFINITY; column_count];
        for (index, node) in nodes.iter().enumerate() {
            let (Some(origin), Some(label)) = (sankey.label_origin(index, font_size), node.label)
            else {
                continue;
            };
            let column = node.column.as_usize();
            let baseline = &mut baselines[column];
            let mut origin = origin;
            origin.y = origin
                .y
                .clamp(font_size.as_f64() + 1.0, f64::from(height) - 2.0)
                .max(*baseline);
            *baseline = origin.y + LABEL_PITCH;
            if let Some(rect) = sankey.node_rect(index) {
                origin.x = rect.min.x + rect.width() + NODE_GAP;
            }
            // Room until the next column's first bar - nodes iterate
            // in stacking order, so that bar is the first rect found
            // for `column + 1`. The last column's labels get the
            // right margin up to the canvas edge.
            let right = nodes
                .iter()
                .enumerate()
                .skip(index + 1)
                .find(|(_, next)| next.column.as_usize() > column)
                .and_then(|(next, _)| sankey.node_rect(next))
                .map(|rect| rect.min.x - NODE_GAP)
                .unwrap_or(f64::from(width) - 2.0);
            let text = fit_label(&target, label, font_size, right - origin.x);
            let _ = target.draw_text(
                None,
                origin.into(),
                &text,
                font_size,
                SceneColor::Label.color(),
            );
        }
    });
    (area, flows)
}

/// Tick-side feed: folds `s` into the smoothing cell and keeps the
/// area's visibility in sync - hidden while every smoothed flow is
/// dead so the card collapses back to its empty state.
pub(crate) fn feed_sankey(s: &SharedState, flows: &Rc<RefCell<Flows>>, area: &DrawingArea) {
    let mut flows = flows.borrow_mut();
    flows.update(&Flows::from_state(s));
    let active = flows.active();
    area.set_visible(active);
    drop(flows);
    // Dead flows draw nothing - the decaying animation repaints
    // only while at least one flow is alive.
    if active {
        area.queue_draw();
    }
}

/// The column count a node set spans - highest `SankeyNode::column`
/// plus one (mirrors `Sankey::column_count`, needed before the spec
/// exists so the gaps can be sized for the labels).
fn sankey_column_count(nodes: &[SankeyNode]) -> usize {
    nodes
        .iter()
        .map(|node| node.column.as_usize())
        .max()
        .map_or(0, |max| max + 1)
}

/// `label` shortened with a trailing ellipsis until `text_extent`
/// fits `max_width` - the original text when it already fits, a
/// bare ellipsis when nothing does.
fn fit_label(target: &CairoTarget, label: &str, font_size: Pixels<f32>, max_width: f64) -> String {
    let fits = |text: &str| {
        target
            .text_extent(None, text, font_size)
            .map(|extent| extent.x <= max_width)
            .unwrap_or(false)
    };
    if fits(label) {
        return label.to_string();
    }
    let mut fitted = label.to_string();
    loop {
        if fitted.pop().is_none() {
            return "…".to_string();
        }
        let candidate = format!("{fitted}…");
        if fits(&candidate) {
            return candidate;
        }
    }
}
