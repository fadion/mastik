//! One row of the layers tree: its component mark, badge, thumbnail and hand-drawn
//! controls, how it is painted, its in-place rename, and what a press or key on it does.

use super::*;

/// The room a component mark takes at a row's right edge (§15 D981) — the dot
/// for an override, `+` for a layer of the instance's own. With a mark, a badge's
/// right edge sits this far in from the row's edge rather than 4.
const MARK_SLOT: f32 = 9.0;

/// A row's component mark (§15 D981).
///
/// A removed or reordered child marks its parent's row, with a tooltip naming what
/// ([`child_drift_tip`]); *Restore children* in the row's menu is offered on
/// exactly those rows and puts back what the tooltip names (§15 D1003 (9)).
/// The scope is the row's fold (§15 D1004 (2)): collapsed, every removed child and
/// changed order anywhere in the subtree (`reset::subtree_child_drift`); expanded,
/// the row's own children only (`reset::child_drift`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowMark {
    /// An override — on the row, or, collapsed, anything inside it differing; and
    /// on a parent whose own children differ, either way.
    Override,
    /// A layer of the instance's own.
    Local,
}

/// The tooltip on a parent row whose children differ from its source's —
/// *"1 removed · order changed"* — or `None` when they do not.
pub(crate) fn child_drift_tip(d: mastik_core::reset::ChildDrift) -> Option<String> {
    let mut parts = Vec::new();
    if d.removed > 0 {
        parts.push(format!("{} removed", d.removed));
    }
    if d.order {
        parts.push("order changed".to_string());
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The tooltip a row with `mark` wears, `own` the units of its own overrides:
/// every mark has its words, since it steps aside while the row is hovered. A
/// parent whose children differ says how first.
fn mark_tip(
    mark: Option<RowMark>,
    children: mastik_core::reset::ChildDrift,
    own: usize,
) -> Option<String> {
    child_drift_tip(children).or_else(|| match mark? {
        RowMark::Local => Some(super::super::component::INSTANCE_OWN.to_string()),
        RowMark::Override if own > 0 => Some(match own {
            1 => "1 override of its main".to_string(),
            n => format!("{n} overrides of its main"),
        }),
        RowMark::Override => Some("Something inside differs from its main".to_string()),
    })
}

/// What a row's tooltip counts and its *Restore children* restores, by its fold:
/// `folded`, the whole subtree; else `id`'s own children. Never a field.
pub(crate) fn child_drift_scoped(
    doc: &mastik_core::Document,
    id: NodeId,
    folded: bool,
) -> mastik_core::reset::ChildDrift {
    if folded {
        mastik_core::reset::subtree_child_drift(doc, id)
    } else {
        mastik_core::reset::child_drift(doc, id)
    }
}

/// Whether a picture row shows its thumbnail in the icon slot: not when the row
/// wears the hexagon (`Some` for a main or an instance root), its one component
/// mark (§15 D981). A free function because a headless app never decodes the
/// texture, so the row cannot be asked.
fn wears_thumbnail(hexagon: Option<bool>) -> bool {
    hexagon.is_none()
}

/// Whether any paint on `node` names a picture `store` cannot draw (§15 D179).
///
/// Asked of the decode cache rather than the document, so a dead link and bytes
/// that will not decode count as well as a dangling id. Fills and strokes both:
/// the row speaks for the layer, and a missing border picture is as broken as a
/// missing middle. Hidden paints are skipped, and so is a picture still decoding
/// off the frame, which the canvas draws as nothing yet rather than missing.
pub(crate) fn picture_missing(store: &mastik_render::ImageStore, node: &mastik_core::Node) -> bool {
    let paint = node.paint();
    paint
        .fills
        .iter()
        .filter(|f| f.visible)
        .map(|f| &f.brush)
        .chain(paint.strokes.iter().filter(|s| s.visible).map(|s| &s.brush))
        // A bound paint is a solid, never a picture.
        .any(|b| match b.literal() {
            Some(mastik_core::Brush::Image(img)) => {
                store.get(&img.image.id).is_none() && !store.pending(&img.image.id)
            }
            _ => false,
        })
}

/// The picture a row draws a thumbnail of: the first visible fill that is one.
///
/// Narrower than [`picture_missing`]: a stroke's picture is nothing in a small
/// square. The first fill rather than the topmost-opaque one, to avoid alpha
/// arithmetic here. It answers with the whole brush because [`thumb_tint`] needs
/// its alpha (§15 D784).
fn picture_of(node: &mastik_core::Node) -> Option<&mastik_core::ImageBrush> {
    node.paint()
        .fills
        .iter()
        .filter(|f| f.visible)
        .find_map(|f| match f.brush.literal() {
            Some(mastik_core::Brush::Image(img)) => Some(img),
            _ => None,
        })
}

/// The tint a row's thumbnail is drawn with: the row's dimming (the 40% a dimmed
/// glyph takes) and the picture's own alpha, composed rather than one winning
/// (§15 D784). A named function so a headless test can reach the decision.
fn thumb_tint(dimmed: bool, picture: Option<&mastik_core::ImageBrush>) -> egui::Color32 {
    let base = match dimmed {
        true => egui::Color32::from_white_alpha(102),
        false => egui::Color32::WHITE,
    };
    base.gamma_multiply(picture.map_or(1.0, crate::panels::paint::image_brush_alpha))
}

/// Half the width of a row control's hit band, either side of its centre x. One
/// number for click and hover, so a control cannot light up where it cannot be
/// pressed; [`RowTargets`] is the one answer both ask.
const CONTROL_HIT: f32 = 9.0;

/// Which of a row's three hand-drawn controls a point lands on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RowHit {
    Caret,
    Eye,
    Lock,
}

/// Where a row's controls are, and which of them it is showing.
///
/// `None` means the row is not drawing that one at all — a childless row has no
/// caret, and a resting visible row shows no eye — so it cannot be pressed and
/// must not light up either.
#[derive(Clone, Copy, Default)]
struct RowTargets {
    caret: Option<f32>,
    eye: Option<f32>,
    lock: Option<f32>,
}

impl RowTargets {
    /// The control at `x`, resolved caret, then eye, then lock — the click's own
    /// order, which matters where bands overlap on a deep, narrow panel.
    fn at(&self, x: f32) -> Option<RowHit> {
        let near = |c: &Option<f32>| c.is_some_and(|at| (x - at).abs() <= CONTROL_HIT);
        if near(&self.caret) {
            Some(RowHit::Caret)
        } else if near(&self.eye) {
            Some(RowHit::Eye)
        } else if near(&self.lock) {
            Some(RowHit::Lock)
        } else {
            None
        }
    }
}

/// The control a key on the focused row `resp` presses: `→` opens a folded group
/// and `←` folds an open one (the caret), `Ctrl+Shift+H` the eye, `Ctrl+Shift+L`
/// the lock, the chords hide and lock answer to everywhere. And the row `↑`/`↓`
/// step the focus by, which the tree moves (`MastikApp::tree_rows`).
fn row_keys(
    ui: &egui::Ui,
    resp: &egui::Response,
    has_children: bool,
    expanded: bool,
) -> (Option<RowHit>, i8) {
    let keys = crate::ui::arrow_keys(ui, resp, true, true);
    if has_children && (keys.x > 0 && !expanded || keys.x < 0 && expanded) {
        return (Some(RowHit::Caret), keys.y);
    }
    if !resp.has_focus() {
        return (None, 0);
    }
    let hit = ui.input(|i| {
        let chord = i.modifiers.command && i.modifiers.shift && !i.modifiers.alt;
        if chord && i.key_pressed(egui::Key::H) {
            Some(RowHit::Eye)
        } else if chord && i.key_pressed(egui::Key::L) {
            Some(RowHit::Lock)
        } else {
            None
        }
    });
    (hit, keys.y)
}

/// The one remark a resting row makes at its right-hand end.
enum RowBadge {
    /// An artboard's `800 × 600`.
    Text(String),
    /// An icon glyph and the type size that puts it on the word's ink height.
    /// The size travels with the glyph because it differs per glyph
    /// ([`BADGE_BOUND`], [`BADGE_BASE`], [`BADGE_MASK`]).
    Icon(&'static str, f32),
}

/// How far short of what the row draws on its right a long name starts to be
/// covered.
const NAME_CLEAR: f32 = 6.0;

/// What a row draws on its right, for [`name_limit`]: each is an x on the row, or
/// absent when this row does not draw it.
struct NameLimit {
    row_right: f32,
    /// A component mark at the row's very edge.
    mark: bool,
    /// The lock's centre, drawn hovered or locked.
    lock: Option<f32>,
    /// The eye's centre, and whether it wears the bound capsule.
    eye: Option<(f32, bool)>,
    /// Where a resting badge (a frame's size) begins.
    badge_left: Option<f32>,
}

/// Where a layer row's name room ends: short of the leftmost thing the row draws on
/// its right, and a point inside the row's own edge, which is the panel's. A name
/// running past it is covered from here ([`cover_row_end`]).
fn name_limit(l: NameLimit) -> f32 {
    let mut right = match l.mark {
        true => l.row_right - MARK_SLOT,
        false => l.row_right - 1.0,
    };
    if let Some(lock) = l.lock {
        right = right.min(lock - ICON_PT / 2.0 - NAME_CLEAR);
    }
    if let Some((eye, bound)) = l.eye {
        let half = if bound { BOUND_EYE.x } else { ICON_PT } / 2.0;
        right = right.min(eye - half - NAME_CLEAR);
    }
    if let Some(badge) = l.badge_left {
        right = right.min(badge - NAME_CLEAR);
    }
    right
}

/// How far a name fades out before the row's pinned controls.
const NAME_FADE: f32 = 24.0;
/// The solid ground a covered name leaves before the controls, on top of
/// [`NAME_CLEAR`].
const COVER_PAD: f32 = 6.0;

/// The tint a row lays over the panel: dragged, selected, hovered, or none.
fn row_tint(dragged: bool, selected: bool, hovered: bool) -> Option<egui::Color32> {
    if dragged {
        Some(theme::color::text_a(20))
    } else if selected {
        Some(color::SELECT_ROW)
    } else if hovered {
        // The list rows' one hover ground (`ui::list_row_ground`).
        Some(color::hover())
    } else {
        None
    }
}

/// What a row looks like under its tint, opaque, for covering a name with.
fn row_ground(dragged: bool, selected: bool, hovered: bool) -> egui::Color32 {
    let panel = color::panel();
    row_tint(dragged, selected, hovered).map_or(panel, |t| panel.blend(t))
}

/// Hide a name that runs on under the row's pinned controls: the row's own ground
/// from [`COVER_PAD`] before `from` to the right of `row`, the row's part in view,
/// faded in over [`NAME_FADE`] before that.
fn cover_row_end(p: &egui::Painter, row: egui::Rect, from: f32, ground: egui::Color32) {
    let from = from - COVER_PAD;
    let solid = egui::Rect::from_min_max(egui::pos2(from, row.top()), row.right_bottom());
    p.rect_filled(
        solid,
        egui::CornerRadius {
            ne: crate::ui::LIST_ROW_RADIUS,
            se: crate::ui::LIST_ROW_RADIUS,
            ..Default::default()
        },
        ground,
    );
    // A point into the solid, over its anti-aliased left edge, or the name shows
    // through the seam between the two.
    let fade = egui::Rect::from_min_max(
        egui::pos2(from - NAME_FADE, row.top()),
        egui::pos2(from + 1.0, row.bottom()),
    );
    let clear = egui::Color32::TRANSPARENT;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(fade.left_top(), clear);
    mesh.colored_vertex(egui::pos2(from, row.top()), ground);
    mesh.colored_vertex(egui::pos2(from, row.bottom()), ground);
    mesh.colored_vertex(fade.left_bottom(), clear);
    mesh.colored_vertex(fade.right_top(), ground);
    mesh.colored_vertex(fade.right_bottom(), ground);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh.add_triangle(1, 4, 5);
    mesh.add_triangle(1, 5, 2);
    p.add(egui::Shape::mesh(mesh));
}

/// Type size for the subtract base's `diamond`, so it inks the same height as the
/// worded badge beside it (`800 × 600` at 10.5). Measured from the galley's
/// `uv_rect`; the two match at 100%–200% scaling (pixel snapping makes the
/// neighbouring quarter points miss by a row), and
/// `the_base_badge_inks_as_tall_as_the_worded_one` holds it. It matches the word,
/// not the 15pt hover controls: a badge is an annotation.
const BADGE_BASE: f32 = 9.75;

/// Type size for a bound layer's `property-bound`, measured the same way.
const BADGE_BOUND: f32 = 11.0;

/// Type size for a mask's `mask`, measured the same way; at 10.0 it inks
/// the word's height at all four scalings (11.0 is too tall at 125% and 150%).
const BADGE_MASK: f32 = 10.0;

/// Type size for a mirrored path's `flip-horizontal`, measured the same way: the
/// word's height at 100%, 150% and 200%, and the nearer device row at 125%.
const BADGE_MIRROR: f32 = 11.0;

/// Type size for a radial path's `radial-symmetry`, measured the same way.
const BADGE_RADIAL: f32 = 11.0;

/// Whether `node` is the shape a `Subtract` cuts into — its base operand, the
/// one thing about a boolean the tree shows without saying (§15 D244). Operand
/// order is child order (§15 D113) and only `Subtract` reads it, so the base is
/// `children[0]`, on the tree's bottom row. Asked of the parent, because being a
/// base is not a property of the shape.
fn subtract_base(doc: &mastik_core::Document, node: &mastik_core::Node) -> bool {
    let Some(parent) = node.parent().and_then(|p| doc.get(p)) else {
        return false;
    };
    matches!(
        parent.kind(),
        NodeKind::Boolean {
            op: mastik_core::BoolOp::Subtract
        }
    ) && parent.children().first() == Some(&node.id())
}

/// The tag a code export writes `node` as, for its row's badge, when it is not
/// one of the four plain elements: its own element, or `li` on Automatic in a
/// list. A kind not offered an element shows none.
fn element_tag(doc: &mastik_core::Document, node: &mastik_core::Node) -> Option<&'static str> {
    use mastik_core::element;
    let offered = element::offered(node.kind())?;
    match node.element().filter(|e| offered.contains(e)) {
        Some(e) => Some(e.tag()),
        None => element::in_list(doc, node.id()).then_some("li"),
    }
}

/// How many layers tile each pattern source, worked out once per revision.
fn pattern_users(
    ctx: &egui::Context,
    doc: &mastik_core::Document,
    revision: u64,
) -> std::sync::Arc<rustc_hash::FxHashMap<NodeId, usize>> {
    type Counts = (u64, std::sync::Arc<rustc_hash::FxHashMap<NodeId, usize>>);
    let id = egui::Id::unique("layers-pattern-users");
    if let Some((at, counts)) = ctx.data(|d| d.get_temp::<Counts>(id))
        && at == revision
    {
        return counts;
    }
    let counts: rustc_hash::FxHashMap<NodeId, usize> = mastik_core::pattern::users(doc)
        .into_iter()
        .map(|(s, users)| (s, users.len()))
        .collect();
    let counts = std::sync::Arc::new(counts);
    ctx.data_mut(|d| d.insert_temp::<Counts>(id, (revision, counts.clone())));
    counts
}

/// Where the [`crate::ui::label_edit`] rename field goes on a row whose name is
/// painted from `left`: the full row height, starting
/// [`crate::ui::INLINE_EDIT_PAD_X`] left of the name, so the text does not shift
/// when the rename opens, and ending at `right`, where the painted name's room
/// ends ([`name_limit`]): the field has no ground to cover the row's badge, eye,
/// lock or mark.
fn rename_field_rect(row: egui::Rect, left: f32, right: f32) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(left - crate::ui::INLINE_EDIT_PAD_X, row.top()),
        egui::pos2(right.max(left), row.bottom()),
    )
}

/// The same colour at a fixed alpha, for the 40% treatment a locked or hidden
/// row gets. `Color32` is premultiplied, so the components are rescaled with the
/// alpha rather than overwriting `a`.
fn dim_to(c: egui::Color32, alpha: u8) -> egui::Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    egui::Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

impl MastikApp {
    /// The in-place rename field, laid over the row where its name was.
    ///
    /// Buffered, so one rename is one undo step. Enter and clicking away keep it;
    /// Escape or an empty name discards it.
    fn layer_rename_field(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        row: egui::Rect,
        (left, right): (f32, f32),
    ) {
        let Some((_, text)) = &self.layers.renaming_layer else {
            return;
        };
        let mut buf = text.clone();
        // Focus is requested here, once, on the frame the field first draws:
        // requesting it when a door opens the rename hands AccessKit a
        // focused id with no node, and `accesskit_consumer` panics. It must stay a
        // one-shot; re-requesting whenever focus is absent would regrab it on the
        // frame Enter or Escape takes it away.
        let fid = rename_field_id(id);
        if crate::ui::widget_rect(ui.ctx(), fid).is_none() {
            ui.ctx().memory_mut(|m| m.request_focus(fid));
        }
        // Sits where the painted name sat — see `rename_field_rect`.
        let field = rename_field_rect(row, left, right);
        let resp = crate::ui::label_edit(ui, field, &mut buf, fid);
        if let Some((_, stored)) = &mut self.layers.renaming_layer {
            *stored = buf.clone();
        }

        // A press anywhere else ends the rename: hand-painted surfaces never take
        // focus themselves. Gated on the field holding focus, so the double-click
        // that opened it cannot close it.
        if resp.has_focus() {
            let pressed_elsewhere = ui.input(|i| i.pointer.any_pressed())
                && ui
                    .ctx()
                    .pointer_interact_pos()
                    .is_none_or(|p| !field.contains(p));
            if pressed_elsewhere {
                ui.ctx()
                    .memory_mut(|m| m.surrender_focus(rename_field_id(id)));
            }
        }

        // Escape is read before the commit: once focus is gone it is the only
        // thing saying which of the two happened.
        if resp.lost_focus() {
            let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
            let name = buf.trim().to_string();
            self.layers.renaming_layer = None;
            if !cancelled
                && !name.is_empty()
                && self.session.doc.get(id).is_some_and(|n| n.name() != name)
            {
                self.session.name_step("Rename", icon::CURSOR_TEXT);
                self.session
                    .commit(Transaction(vec![Operation::SetName { id, name }]));
            }
        }
    }

    /// One row in view: its widget, its ink and what a press on it does. `row` is
    /// its [`TreeRow`], placed by [`Self::tree_rows`]; the row records whether it is
    /// selected and hovered for the guides.
    pub(super) fn layers_row(&mut self, ui: &mut egui::Ui, f: FlatRow, row: &mut TreeRow) {
        let FlatRow {
            id,
            depth,
            has_children,
            expanded,
            ..
        } = f;
        let Some(node) = self.session.doc.get(id) else {
            return;
        };
        // What the layer shows, a bound visibility resolved (§15 D1059); the eye's
        // click writes the opposite, which detaches the binding.
        let visible = self.session.doc.shown(id);
        // Bound to a boolean variable, the eye stays drawn in the capsule (§15 D1060).
        let bound_eye = node.visible_var().is_some();
        let locked = node.locked();
        let name = node.name().to_string();
        let (glyph, mut glyph_col) = node_icon(node);
        // A main or an instance wears the hexagon in place of its kind's glyph (§15
        // D981): filled for a main (`ui::paint_hexagon_filled`), outline for an
        // instance, neutral selected or not.
        let hexagon = if node.component() {
            Some(true)
        } else if mastik_core::component::instance_root(&self.session.doc, id) == Some(id) {
            Some(false)
        } else {
            None
        };
        let glyph = if hexagon.is_some() {
            icon::HEXAGON
        } else {
            glyph
        };
        // A layer whose picture cannot be drawn wears the warning colour (§15 D179),
        // and so does a boolean the arithmetic gave up on (§15 D239). That is
        // `boolean_failed`, never "the outline is missing": an empty intersection is
        // on purpose.
        if picture_missing(self.canvas.images(), node) || self.session.resolved.boolean_failed(id) {
            glyph_col = theme::color::warn();
        }
        // Cloned so the node's borrow ends before the painting below.
        let picture = picture_of(node).cloned();
        let is_slice = matches!(node.kind(), NodeKind::Slice { .. });
        // The right-hand end of a resting row: one slot (the one the eye and lock
        // take over on hover) for several remarks, in priority order — mask (a mask
        // draws nothing, so its row is the only sign the layer exists), a folded
        // set's variant count, `{}` for a component-property binding, the HTML
        // element's tag, a brush's link or wearers, a pattern's source, a list's rows, then a
        // frame's size, a subtract's base or a mirrored path's mirror.
        let doc = &self.session.doc;
        let set_count = (node.set().is_some() && self.layers.collapsed.contains(&id))
            .then(|| mastik_core::variant::variants(doc, id).len());
        let bound = mastik_core::variant::owner_above(doc, id)
            .and_then(|o| doc.get(o))
            .is_some_and(|o| o.props().iter().any(|p| p.bound.contains(&id)));
        let wearers = self
            .session
            .resolved
            .brushed()
            .filter(|(_, brush)| *brush == id)
            .count();
        let mut brush_tip = None;
        let tilers = pattern_users(ui.ctx(), doc, self.session.revision())
            .get(&id)
            .copied()
            .unwrap_or(0);
        // In Motion mode a layer the shown timeline animates carries a key.
        let keyed = self.motion_mode()
            && self.session.motion.scope.is_some_and(|s| {
                crate::motion::on_scope(doc, id, s)
                    && !crate::motion::own_tracks(doc, s, id).is_empty()
            });
        let badge = if node.mask() {
            Some(RowBadge::Icon(icon::MASK, BADGE_MASK))
        } else if keyed {
            Some(RowBadge::Icon(icon::KEYFRAME, BADGE_BASE))
        } else if let Some(n) = set_count {
            Some(RowBadge::Text(match n {
                1 => "1 variant".to_string(),
                n => format!("{n} variants"),
            }))
        } else if bound {
            Some(RowBadge::Icon(icon::PROPERTY_BOUND, BADGE_BOUND))
        } else if let Some(tag) = element_tag(doc, node) {
            // What the layer is in code, where that is not a plain element.
            Some(RowBadge::Text(tag.to_string()))
        } else if let Some(link) = node.brush().filter(|l| doc.contains(l.of)) {
            // The brush it wears.
            Some(RowBadge::Text(
                crate::private::layer(doc, link.of).into_owned(),
            ))
        } else if wearers > 0 {
            // How many layers wear it.
            brush_tip = Some(match wearers {
                1 => "The brush of 1 layer".to_string(),
                n => format!("The brush of {n} layers"),
            });
            Some(RowBadge::Text(format!("brush · {wearers}")))
        } else if tilers > 0 {
            // A pattern's source, so deleting it is no surprise.
            brush_tip = Some(match tilers {
                1 => "Tiled as a pattern by 1 layer".to_string(),
                n => format!("Tiled as a pattern by {n} layers"),
            });
            Some(RowBadge::Text("pattern".to_string()))
        } else if node.list().is_some() {
            // A list's rows in its canvas tab's words, in place of its size.
            Some(RowBadge::Text(crate::data::lists::list_count(doc, id).0))
        } else {
            // The frame's used size (§15 D868): where container layout put it.
            match self.session.resolved.used_kind_of(node) {
                NodeKind::Artboard { size, .. } => Some(RowBadge::Text(format!(
                    "{} × {}",
                    size.width as i64, size.height as i64
                ))),
                NodeKind::Path { mirror, .. }
                    if mirror.is_radial() && !subtract_base(doc, node) =>
                {
                    Some(RowBadge::Icon(icon::RADIAL_SYMMETRY, BADGE_RADIAL))
                }
                NodeKind::Path { mirror, .. } if !mirror.is_none() && !subtract_base(doc, node) => {
                    Some(RowBadge::Icon(icon::FLIP_HORIZONTAL, BADGE_MIRROR))
                }
                _ => subtract_base(&self.session.doc, node)
                    .then_some(RowBadge::Icon(icon::DIAMOND, BADGE_BASE)),
            }
        };
        // A glyph badge's words, and a brush's count, for the row's tooltip:
        // hovered, the eye and lock take the badge's slot, so the badge itself is
        // never under the pointer.
        let badge_tip: Option<String> = match &badge {
            Some(RowBadge::Icon(g, _)) if *g == icon::MASK => Some("A mask".into()),
            Some(RowBadge::Icon(g, _)) if *g == icon::PROPERTY_BOUND => {
                Some("Bound to a component property".into())
            }
            Some(RowBadge::Icon(g, _)) if *g == icon::DIAMOND => {
                Some("The subtraction's base".into())
            }
            Some(RowBadge::Icon(g, _)) if *g == icon::KEYFRAME => {
                Some("Animated on this timeline".into())
            }
            Some(RowBadge::Icon(g, _)) if *g == icon::FLIP_HORIZONTAL => {
                Some("Mirrored path".into())
            }
            Some(RowBadge::Icon(g, _)) if *g == icon::RADIAL_SYMMETRY => {
                Some("Path repeated around a centre".into())
            }
            _ => brush_tip,
        };
        // (node borrow ends here — safe to mutate self below)

        let selected = self.session.selection.contains(id);
        // The row's component mark (§15 D981): `+` for a layer of an instance's
        // own, a dot for an override — on the holding row while expanded, on a
        // collapsed row for anything inside differing from its main. A parent
        // whose children differ (removed or reordered) carries the dot too, with
        // a tooltip naming what; collapsed, it counts the whole subtree (§15
        // D1003 (9), D1004 (2), `child_drift_of`).
        let (mark, children_tip) = {
            let doc = &self.session.doc;
            let in_instance = doc
                .get(id)
                .and_then(|n| n.parent())
                .and_then(|p| mastik_core::component::instance_root(doc, p))
                .is_some();
            let local = in_instance
                && doc.get(id).is_some_and(|n| {
                    n.link()
                        .is_none_or(|l| doc.get(l).is_some_and(|l| l.component()))
                });
            let copy = in_instance || hexagon == Some(false);
            let children = if copy && !local {
                self.child_drift_of(id)
            } else {
                Default::default()
            };
            let own: usize = mastik_core::reset::overrides(&self.session.doc, id)
                .iter()
                .map(|o| o.units)
                .sum();
            let mark = if local {
                Some(RowMark::Local)
            } else if has_children && !expanded && copy {
                let d = self.drift_of(id);
                (d.any() || d.local > 0).then_some(RowMark::Override)
            } else {
                (children.any() || own > 0).then_some(RowMark::Override)
            };
            (mark, mark_tip(mark, children, own))
        };

        let rect = row.rect;
        let resp = ui.interact(rect, row_id(id), egui::Sense::click_and_drag());
        // The mark's and the badge's words, on the row they sit on.
        let tip = match (&children_tip, badge_tip) {
            (Some(m), Some(b)) => Some(format!("{b}\n{m}")),
            (Some(m), None) => Some(m.clone()),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let hovered = resp.hovered();
        let being_dragged = self
            .layers
            .drag
            .as_ref()
            .is_some_and(|d| d.ids.contains(&id));

        // The drop target is read in [`MastikApp::drop_hint`] from the rects this
        // walk collects, against `pointer_interact_pos`, never `resp.hovered()`:
        // during a drag egui reports only the dragged widget as hovered (§15 D19).

        // Asked before the painter is taken, for the borrows. `None` for no
        // picture, one the store cannot draw, or one the pass's budget deferred
        // (all fall back to the glyph), and never for a main or an instance,
        // whose hexagon is the row's component mark (§15 D981).
        let thumb = picture
            .as_ref()
            .filter(|_| wears_thumbnail(hexagon))
            .and_then(|b| {
                self.thumbs
                    .texture(ui.ctx(), self.canvas.images(), &b.image, THUMB)
            });
        // The part of the row in view, inset by the tree's padding: the row is as
        // wide as the widest name in view and scrolls sideways under it, while
        // the tint, the controls, the badge and the mark stay pinned to it.
        // The view itself, not its overlap with the row: scrolled to the end, the
        // row can stop a few points short of the view, and the controls with it.
        let band = egui::Rect::from_x_y_ranges(self.tree_band_x(rect), rect.y_range());
        // Scrolled sideways, nothing of the row draws in the gutter beside its tint.
        let clip = ui.painter().clip_rect();
        let clipped = ui.painter().with_clip_rect(
            egui::Rect::from_x_y_ranges(band.x_range(), clip.y_range()).intersect(clip),
        );
        let p = &clipped;
        let r4 = egui::CornerRadius::same(crate::ui::LIST_ROW_RADIUS);
        if let Some(tint) = row_tint(being_dragged, selected, hovered) {
            p.rect_filled(band, r4, tint);
        }
        let cy = rect.center().y;
        let left = rect.left();
        let caret_x = caret_column(left, depth);
        // Right-side controls: eye / lock (on hover, or when toggled off),
        // [`EYE_PITCH`] apart. Their x's are worked out before the caret is
        // painted because all three go into one [`RowTargets`].
        let right = band.right();
        let lock_x = right - LOCK_INSET;
        let eye_x = lock_x - EYE_PITCH;
        // Also while bound (§15 D1060), as a hidden layer's eye is.
        // The keyboard on the row shows them as the pointer does: they are its keys.
        let near = hovered || resp.has_focus();
        let show_eye = near || !visible || bound_eye;
        let show_lock = near || locked;
        let targets = RowTargets {
            caret: has_children.then_some(caret_x),
            eye: show_eye.then_some(eye_x),
            // Not gated on `show_lock`: a press only arrives with the pointer on
            // the row, which is what `show_lock` already means.
            lock: Some(lock_x),
        };
        // The control the pointer is on, as opposed to the row (§15 D246).
        let under = resp.hover_pos().and_then(|q| targets.at(q.x));
        // The eye and the lock name their act, as the menu and the undo step do;
        // elsewhere the row says its mark's and its badge's words.
        use crate::input::{Action, tip as chord_tip};
        let tip = match under {
            Some(RowHit::Eye) if show_eye => Some(match visible {
                true => chord_tip("Hide", Action::ToggleHidden),
                false => chord_tip("Show", Action::ToggleHidden),
            }),
            Some(RowHit::Lock) => Some(match locked {
                true => chord_tip("Unlock", Action::ToggleLocked),
                false => chord_tip("Lock", Action::ToggleLocked),
            }),
            _ => tip,
        };
        let resp = match &tip {
            Some(tip) => resp.on_hover_text(tip),
            None => resp,
        };
        // A hovered control lights to `strong()` from every resting colour, with
        // no ground behind it (the row has its own hover ground).
        let lit = |on: bool, resting: egui::Color32| {
            if on { theme::text::strong() } else { resting }
        };
        if has_children {
            p.text(
                egui::pos2(caret_x, cy),
                egui::Align2::CENTER_CENTER,
                if expanded {
                    icon::CARET_DOWN
                } else {
                    icon::CARET_RIGHT
                },
                theme::icon_font(crate::ui::FOLD_CARET_PT),
                lit(under == Some(RowHit::Caret), theme::text::dim()),
            );
        }
        // A childless row reclaims the caret's 16px, except at the top level,
        // where a frame with a caret would sit right of the loose shape above
        // it and look like its child: depth 1 always leaves the room.
        let caret_room = has_children || depth == 1;
        let icon_x = left + icon_offset(depth, caret_room);
        row.selected = selected;
        row.hovered = hovered;
        // Not during a row drag: the drop line is the answer then. Nor for a row a
        // fast scroll carries under a still pointer.
        if hovered && !selected && self.layers.drag.is_none() && self.layers.pace.points(ui.ctx()) {
            self.layers.hover = Some(id);
        }
        // A locked or hidden layer is drawn at 40% throughout, glyph and name,
        // and so is a slice, which never shows.
        let dimmed = locked || !visible || is_slice;
        // The container an in-flight drop would land in: the line says where
        // but not which group, so its text and icon go blue. A frame behind the
        // line ([`LayerDrag::lit`]).
        let drop_host = self.layers.drag.as_ref().is_some_and(|d| d.lit == Some(id));
        // A selected row wears the selection hue, not the chrome accent. The
        // drop host outranks selection and dimming (a drag is a question asked
        // now, §15 D331; a hidden group still takes children). The name takes
        // its glyph's ink: blue, or white beside a component's hexagon.
        let name_col = match (drop_host, selected, dimmed) {
            (true, ..) => color::select_ink(),
            (_, true, _) if hexagon.is_some() => color::text(),
            (_, true, _) => color::select_ink(),
            (_, false, true) => theme::text::off(),
            (_, false, false) => theme::text::muted(),
        };
        let glyph_col = match (drop_host, selected, dimmed) {
            (true, ..) => color::select_ink(),
            (_, true, _) if hexagon.is_some() => theme::text::strong(),
            (_, true, _) => color::select_ink(),
            (_, false, true) => dim_to(glyph_col, 102),
            (_, false, false) => glyph_col,
        };
        match thumb {
            // Centred where the glyph would be, as it replaces it. Rounded by
            // the tessellator, not `ui::mask_corners`, which paints corners in
            // the ground colour and a row has three grounds.
            Some(id) => {
                p.add(egui::Shape::Rect(
                    egui::epaint::RectShape::filled(
                        egui::Rect::from_center_size(
                            egui::pos2(icon_x, cy),
                            egui::vec2(THUMB, THUMB),
                        ),
                        egui::CornerRadius::same(THUMB_RADIUS),
                        thumb_tint(dimmed, picture.as_ref()),
                    )
                    .with_texture(id, crate::thumbs::FULL_UV),
                ));
            }
            None if hexagon == Some(true) => {
                crate::ui::paint_hexagon_filled(p, egui::pos2(icon_x, cy), ICON_PT, glyph_col);
            }
            None => {
                p.text(
                    egui::pos2(icon_x, cy),
                    egui::Align2::CENTER_CENTER,
                    glyph,
                    theme::icon_font(ICON_PT),
                    glyph_col,
                );
            }
        }
        // The badge is laid out before the name, which is covered short of it. Drawn
        // only while neither lock is: they share the row's end.
        let badge = badge.filter(|_| !locked && !show_lock).map(|b| {
            // One layout for both, differing only in the font.
            let (s, font, worded) = match b {
                RowBadge::Text(s) => (s, egui::FontId::proportional(crate::ui::CAPTION_PT), true),
                RowBadge::Icon(g, size) => (g.to_string(), theme::icon_font(size), false),
            };
            let galley = p.layout_no_wrap(s, font, theme::text::faint());
            // Clear of a component mark, which holds the very edge.
            let edge = if mark.is_some() { MARK_SLOT } else { 4.0 };
            // A worded badge ends before a resting eye (`bound_eye_tests`). A glyph
            // badge sits centred where the lock that takes its slot on hover is,
            // so the swap does not jump.
            let right = match (worded, show_eye) {
                (true, true) => eye_x - BOUND_EYE.x / 2.0 - 4.0,
                (true, false) => right - edge,
                (false, _) => lock_x + galley.size().x / 2.0,
            };
            (galley, right)
        });
        let name_right = name_limit(NameLimit {
            row_right: right,
            mark: mark.is_some(),
            lock: (show_lock || locked).then_some(lock_x),
            eye: show_eye.then_some((eye_x, bound_eye)),
            badge_left: badge.as_ref().map(|(g, right)| right - g.size().x),
        });
        let renaming = matches!(&self.layers.renaming_layer, Some((n, _)) if *n == id);
        if !renaming {
            // Whole, never cut: the tree scrolls sideways to the rest.
            let x = icon_x + NAME_GAP;
            let galley = p.layout_no_wrap(
                name.to_string(),
                egui::FontId::proportional(crate::ui::CONTROL_PT),
                name_col,
            );
            let name_end = x + galley.size().x;
            // Clipped where the cover turns solid: the cover's right corners are
            // rounded to the row's, and a name running under them would show
            // through as a sliver at the panel's edge.
            let mut name_clip = p.clip_rect();
            name_clip.max.x = name_clip.max.x.min(name_right - COVER_PAD + 1.0);
            p.with_clip_rect(name_clip).galley(
                egui::pos2(x, cy - galley.size().y / 2.0),
                galley,
                name_col,
            );
            // Room for the whole name and, scrolled to its end, a hovered row's
            // eye and lock after it. Hovered whatever the row is now, so a
            // hover does not change the width.
            let controls = right
                - name_limit(NameLimit {
                    row_right: right,
                    mark: mark.is_some(),
                    lock: Some(lock_x),
                    eye: Some((eye_x, bound_eye)),
                    badge_left: None,
                });
            self.layers.tree_w = self.layers.tree_w.max(name_end - rect.left() + controls);
            // From where the clip cuts, so no name ends in a hard cut.
            if name_end > name_right - COVER_PAD {
                let ground = row_ground(being_dragged, selected, hovered);
                cover_row_end(p, band, name_right, ground);
            }
        }

        if show_eye {
            if bound_eye {
                crate::ui::paint_bound_capsule(
                    p,
                    egui::Rect::from_center_size(egui::pos2(eye_x, cy), BOUND_EYE),
                    under == Some(RowHit::Eye),
                );
            }
            p.text(
                egui::pos2(eye_x, cy),
                egui::Align2::CENTER_CENTER,
                if visible { icon::EYE } else { icon::EYE_SLASH },
                theme::icon_font(ICON_PT),
                lit(
                    under == Some(RowHit::Eye),
                    if visible {
                        theme::text::dim()
                    } else {
                        theme::text::off()
                    },
                ),
            );
        }
        // An optical lift: a point up sits the lock level with the eye beside it.
        let lock_at = egui::pos2(lock_x, cy - 1.0);
        if locked {
            // A locked layer wears a filled lock permanently, legible while
            // scanning rather than only on hover.
            crate::ui::paint_lock_filled(
                p,
                lock_at,
                ICON_PT,
                lit(under == Some(RowHit::Lock), theme::text::muted()),
                0.0,
            );
        } else if show_lock {
            p.text(
                lock_at,
                egui::Align2::CENTER_CENTER,
                icon::LOCK_SIMPLE_OPEN,
                theme::icon_font(ICON_PT),
                lit(under == Some(RowHit::Lock), theme::text::dim()),
            );
        } else if let Some((galley, right)) = badge {
            let at = egui::Align2::RIGHT_CENTER
                .anchor_size(egui::pos2(right, cy), galley.size())
                .min;
            p.galley(at, galley, theme::text::faint());
        }
        // The mark sits after the lock and eye at the row's very edge, and steps
        // aside while the row is hovered so the hover's controls stand alone; its
        // slot stays reserved, so the eye and lock do not move. The row's tooltip
        // says what the mark stood for (`mark_tip`).
        if let Some(m) = mark.filter(|_| !hovered) {
            let at = egui::pos2(right - MARK_SLOT / 2.0 + 1.0, cy);
            match m {
                RowMark::Override => {
                    crate::ui::override_dot(p, at);
                }
                RowMark::Local => {
                    p.text(
                        at,
                        egui::Align2::CENTER_CENTER,
                        icon::INSTANCE_LOCAL,
                        theme::icon_font(crate::ui::RESET_GLYPH_PT),
                        theme::text::muted(),
                    );
                }
            }
        }

        // Not while renaming: the text field owns the pointer then.
        if resp.drag_started() && !renaming {
            // Dragging something selected carries the set; anything else is
            // selected first, as the canvas does (`begin_select_drag`).
            let ids = if self.session.selection.contains(id) {
                build::outermost(&self.session.doc, self.session.selection.ids())
            } else {
                self.session.selection.set_one(id);
                // Tell the panel (§15 D581), or `sync_tree_to_selection` reads
                // this as news and recentres a partly visible row, scrolling the
                // tree out from under a held pointer.
                self.layers.synced_selection = self.session.selection.ids().to_vec();
                vec![id]
            };
            // The press origin, not the pointer now: egui reports a drag only
            // past its threshold, which would bake that slop into the indent.
            let grab_x = ui
                .input(|i| i.pointer.press_origin())
                .map_or(rect.left(), |p| p.x);
            self.layers.drag = Some(LayerDrag {
                ids,
                target: None,
                grab: (grab_x, depth),
                level: depth,
                lit: None,
                spring: None,
                refused: None,
            });
        }

        // Double-click renames in place. Counted by `ui::double_clicked`, so a
        // click on one row and a fast double-click on the next still renames
        // it (§15 D986).
        // So do `F2` and `Ctrl+R` on the focused row, the keys rename has elsewhere.
        if crate::ui::double_clicked(ui, &resp) || (!renaming && crate::ui::rename_key(ui, &resp)) {
            self.layers.renaming_layer = Some((id, name.clone()));
            // Focus is the field's business: see `layer_rename_field`.
        }
        if renaming {
            self.layer_rename_field(ui, id, rect, (icon_x + NAME_GAP, name_right));
        }

        // The click that dismisses an open menu is spent dismissing it (R4), the
        // tab menu's included.
        let clicked =
            resp.clicked() && !renaming && self.context_menu.is_none() && !self.tabs.menu_was_up;
        // Noted for the next frame's walk, which keeps this row drawn out of view.
        if resp.has_focus() && self.layers.focused_row.is_none() {
            self.layers.focused_row = Some((id, false));
        }
        // The focused row's keys for its own controls: `→`/`←` open and fold it,
        // and the hide and lock chords act on this row, as its eye and lock do.
        let (keyed, step) = if renaming {
            (None, 0)
        } else {
            row_keys(ui, &resp, has_children, expanded)
        };
        if step != 0 {
            self.layers.focus_step = Some((id, step));
        }
        // `Delete` on the focused row deletes as the keymap's does: the selection when
        // the row is in it, else the row alone. The focus goes to the row that takes
        // its place, or the one above when it was the last.
        let delete = !renaming
            && resp.has_focus()
            && ui.input(|i| {
                i.modifiers.is_none()
                    && (i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace))
            });
        if delete {
            if !self.session.selection.contains(id) {
                self.session.selection.set_one(id);
                self.layers.synced_selection = self.session.selection.ids().to_vec();
            }
            self.delete_selection();
            if self.session.doc.get(id).is_none() {
                self.layers.focus_step = Some((id, 1));
            }
            return;
        }
        if clicked || keyed.is_some() {
            // `interact_pointer_pos`, not the hover-based `under`: they can
            // differ on a touch or click-through frame. A keyboard click has none
            // and selects.
            let hit = keyed.or_else(|| resp.interact_pointer_pos().and_then(|q| targets.at(q.x)));
            match hit {
                Some(RowHit::Caret) => {
                    if expanded {
                        self.layers.collapsed.insert(id);
                    } else {
                        self.layers.collapsed.remove(&id);
                    }
                }
                Some(RowHit::Eye) => self.layer_eye(id, visible),
                Some(RowHit::Lock) => {
                    match locked {
                        true => self.session.name_step("Unlock", icon::LOCK_SIMPLE_OPEN),
                        false => self.session.name_step("Lock", icon::LOCK_SIMPLE),
                    }
                    self.session.commit(Transaction(vec![Operation::SetLocked {
                        id,
                        locked: !locked,
                    }]));
                }
                None => self.select_from_row(id, ui),
            }
            // The panel made this selection itself, so it must not read as news
            // and scroll the row away.
            self.layers.synced_selection = self.session.selection.ids().to_vec();
        }

        // The panel's door (`docs/context-menus.md` §1): the only one that
        // reaches a locked or hidden layer, so its menu carries the full set,
        // including *Unlock* (§5.9, C4). C6 needs no code: the press already
        // committed any live rename (`layer_rename_field`).
        // Not after a cancelling right-click, which would reselect with no menu.
        if resp.secondary_clicked() && !self.gesture_cancelled {
            // C2, in the panel: a right-click on a row that is already part of
            // the selection acts on all of it.
            if !self.session.selection.contains(id) {
                self.session.selection.set_one(id);
                self.layers.synced_selection = self.session.selection.ids().to_vec();
            }
            self.open_context_menu(
                ui.ctx(),
                crate::menu::Target::Layer {
                    id,
                    door: crate::menu::Door::Panel,
                },
                None,
            );
        }
    }

    /// What differs among the row `id`'s children, from `caches.child_drift` while
    /// the document is unchanged — the parent row's dot and tooltip (§15 D1003 (9))
    /// and what its *Restore children* is offered for. Its scope is the row's fold
    /// (§15 D1004 (2)): a [collapsed](Self::row_folded) row's whole subtree, an
    /// expanded row's own children.
    pub(crate) fn child_drift_of(&mut self, id: NodeId) -> mastik_core::reset::ChildDrift {
        let folded = self.row_folded(id);
        if let Some(d) = self.child_drift_cached(id, folded) {
            return d;
        }
        let d = child_drift_scoped(&self.session.doc, id, folded);
        self.caches.child_drift.1.insert((id, folded), d);
        d
    }

    /// [`Self::child_drift_of`] for a `&self` caller (the context menu), from the
    /// cache when it is current, computed on a miss.
    pub(crate) fn child_drift_read(&self, id: NodeId) -> mastik_core::reset::ChildDrift {
        let folded = self.row_folded(id);
        (self.caches.child_drift.0 == self.session.revision())
            .then(|| self.caches.child_drift.1.get(&(id, folded)).copied())
            .flatten()
            .unwrap_or_else(|| child_drift_scoped(&self.session.doc, id, folded))
    }

    /// The cache's answer for `(id, folded)`, emptying it first if the document
    /// has changed since it was filled.
    fn child_drift_cached(
        &mut self,
        id: NodeId,
        folded: bool,
    ) -> Option<mastik_core::reset::ChildDrift> {
        let rev = self.session.revision();
        if self.caches.child_drift.0 != rev {
            self.caches.child_drift = (rev, Default::default());
        }
        self.caches.child_drift.1.get(&(id, folded)).copied()
    }
}

#[cfg(test)]
mod rename_layout_tests {
    use super::*;

    use crate::app::MastikApp;
    use crate::input::Action;
    use mastik_core::kurbo::Size;

    /// A headless app holding one rect at the root, and that rect's id.
    fn app_with_a_layer(ctx: &egui::Context) -> (MastikApp, NodeId) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(9);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let rect = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        app.session.adopt_document(doc, None);
        (app, rect)
    }

    /// One frame of the layers tree, wide enough for a row.
    fn frame(app: &mut MastikApp, ctx: &egui::Context) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(300.0, 600.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.layers_tree(ui))
    }

    /// The field asks for the caret on the frame it first draws, and never again.
    /// flip: re-request whenever the field lacks focus → the rename can never be
    /// committed or left.
    #[test]
    fn the_rename_field_asks_for_the_caret_on_the_frame_it_first_draws() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_layer(&ctx);
        app.layers.renaming_layer = Some((id, "Ellipse".to_owned()));

        let _ = frame(&mut app, &ctx);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(rename_field_id(id)),
            "the field has to arrive focused, or the rename opens a box nobody is \
             typing into"
        );

        // What Enter and Escape both do first.
        ctx.memory_mut(|m| m.surrender_focus(rename_field_id(id)));
        let _ = frame(&mut app, &ctx);
        assert_ne!(
            ctx.memory(|m| m.focused()),
            Some(rename_field_id(id)),
            "a field that re-takes focus can never be committed or cancelled"
        );
    }

    /// A glyph badge rests centred where the lock that takes its slot on hover
    /// stands, so the swap does not jump.
    /// flip: a glyph badge ending at the row's edge as a worded one does → fails
    /// at "on the lock's centre".
    #[test]
    fn a_glyph_badge_rests_where_the_lock_shows() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_layer(&ctx);
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetMask { id, mask: true }]))
        );
        let centre_of = |out: &egui::FullOutput, glyph: &str| {
            out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == glyph => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
        };
        let _ = frame(&mut app, &ctx);
        let rest = frame(&mut app, &ctx);
        let badge = centre_of(&rest, icon::MASK).expect("the mask badge at rest");
        let hover = |app: &mut MastikApp| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(300.0, 600.0),
                )),
                events: vec![egui::Event::PointerMoved(egui::pos2(100.0, badge.y))],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| app.layers_tree(ui))
        };
        let _ = hover(&mut app);
        let hovered = hover(&mut app);
        let lock = centre_of(&hovered, icon::LOCK_SIMPLE_OPEN).expect("the lock on hover");
        assert!(
            (badge.x - lock.x).abs() < 0.5,
            "on the lock's centre: badge {badge:?}, lock {lock:?}"
        );
    }

    /// A rename types over the name in place: the row shows no field ground and no
    /// typing edge while the field holds the caret.
    /// flip: `layer_rename_field` through `ui::inline_edit` → fails at "no field ground".
    #[test]
    fn a_rename_shows_no_field_over_the_row() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let (mut app, id) = app_with_a_layer(&ctx);
        app.layers.renaming_layer = Some((id, "Ellipse".to_owned()));
        let _ = frame(&mut app, &ctx);
        let out = frame(&mut app, &ctx);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(rename_field_id(id)),
            "typing"
        );
        let field = color::field();
        let edge = color::accent_700();
        let grounds = out.shapes.iter().any(|c| match &c.shape {
            egui::Shape::Rect(r) => r.fill == field || r.stroke.color == edge,
            _ => false,
        });
        assert!(!grounds, "no field ground or edge");
    }

    /// The groundless rename stops short of what the row draws at its end, here a
    /// hovered row's lock, as the painted name does.
    /// flip: `rename_field_rect` running to the row's edge → fails at "short of the lock".
    #[test]
    fn a_rename_stops_short_of_the_rows_end_glyphs() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_layer(&ctx);
        let lock_at = |out: &egui::FullOutput| {
            out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == icon::LOCK_SIMPLE_OPEN => {
                    Some(t.pos.x + t.galley.rect.left())
                }
                _ => None,
            })
        };
        let _ = frame(&mut app, &ctx);
        let rest = frame(&mut app, &ctx);
        let row_y = rest
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("Rect") => {
                    Some(t.pos.y + t.galley.rect.center().y)
                }
                _ => None,
            })
            .expect("the fixture: the row's name");
        let hover = |app: &mut MastikApp| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(300.0, 600.0),
                )),
                events: vec![egui::Event::PointerMoved(egui::pos2(100.0, row_y))],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| app.layers_tree(ui))
        };
        let _ = hover(&mut app);
        let lock = lock_at(&hover(&mut app)).expect("the fixture: the hovered row's lock");
        app.layers.renaming_layer = Some((id, "A long name typed past the row's end".to_owned()));
        let _ = hover(&mut app);
        let _ = hover(&mut app);
        let field = crate::ui::widget_rect(&ctx, rename_field_id(id))
            .expect("the field")
            .rect;
        assert!(
            field.right() < lock,
            "short of the lock: {field:?} vs {lock}"
        );
    }

    /// No frame ends with focus on a widget that frame did not draw (AccessKit
    /// panics on it); the order asserted is the context menu's, drawn after the panel.
    /// flip: request focus in `MastikApp::rename_selection` → fails at the first
    /// `in_the_tree`.
    #[test]
    fn a_rename_opened_after_the_panel_has_drawn_leaves_no_dangling_focus() {
        let ctx = crate::theme::test_context();
        ctx.enable_accesskit();
        let (mut app, id) = app_with_a_layer(&ctx);
        app.session.selection.set_one(id);

        let in_the_tree = |full: &egui::FullOutput, when: &str| {
            let update = full
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("the fixture: AccessKit is on, or this test asserts nothing");
            assert!(
                update.nodes.iter().any(|(nid, _)| *nid == update.focus),
                "{when}: the focus is not among the {} nodes the frame registered, \
                 which is the panic",
                update.nodes.len()
            );
        };

        let opened = {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(300.0, 600.0),
                )),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                app.layers_tree(ui);
                app.dispatch(ui.ctx(), Action::Rename);
            })
        };
        assert!(
            app.layers.renaming_layer.is_some(),
            "the fixture: the rename did open"
        );
        in_the_tree(&opened, "the frame the rename opened in");

        let arrived = frame(&mut app, &ctx);
        in_the_tree(&arrived, "the frame the field arrived in");
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(rename_field_id(id)),
            "and the caret still lands in it, one frame later"
        );
    }

    /// The rename field's text lands exactly on the name it replaces, the rect
    /// starting `INLINE_EDIT_PAD_X` left of it (measured against a real
    /// `Align2::LEFT_CENTER` galley).
    #[test]
    fn the_rename_field_sits_where_the_painted_name_sits() {
        let ctx = crate::theme::test_context();
        let _ = ctx.run_ui(Default::default(), |ui| {
            let row = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(240.0, ROW_H));
            let left = 60.0;
            let painted = ui.painter().text(
                egui::pos2(left, row.center().y),
                egui::Align2::LEFT_CENTER,
                "Ellipse",
                egui::FontId::proportional(crate::ui::CONTROL_PT),
                egui::Color32::WHITE,
            );
            let field = rename_field_rect(row, left, row.right() - 8.0);

            let text_left = field.left() + crate::ui::INLINE_EDIT_PAD_X;
            assert!(
                (text_left - painted.left()).abs() < 0.01,
                "the field's text starts at {text_left} but the name starts at {}",
                painted.left()
            );
            assert!(
                (field.center().y - painted.center().y).abs() < 0.01,
                "the field centres on {} but the name centres on {}",
                field.center().y,
                painted.center().y
            );
            assert!(
                (field.height() - ROW_H).abs() < 0.01,
                "the field is {} tall, not the row's {ROW_H}",
                field.height()
            );
        });
    }
}

#[cfg(test)]
mod missing_picture_tests {
    use super::picture_missing;
    use mastik_core::kurbo::{RoundedRectRadii, Size};
    use mastik_core::peniko::Color;
    use mastik_core::{
        Brush, Document, Fill, IdSource, ImageId, NodeId, NodeKind, Operation, Stroke, StrokeAlign,
        Transaction, image::image_brush,
    };

    /// One rect carrying `fills` and `strokes`.
    fn node_with(fills: Vec<Fill>, strokes: Vec<Stroke>) -> (Document, NodeId) {
        let mut ids = IdSource::new(3);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let rect = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        doc.apply(&Transaction(vec![
            Operation::SetFills {
                id: rect,
                fills: mastik_core::item::keyed_by_position(fills),
            },
            Operation::SetStrokes {
                id: rect,
                strokes: mastik_core::item::keyed_by_position(strokes),
            },
        ]))
        .expect("paint it");
        (doc, rect)
    }

    fn fill(brush: Brush, visible: bool) -> Fill {
        Fill {
            brush: brush.into(),
            visible,
        }
    }

    fn stroke(brush: Brush, visible: bool) -> Stroke {
        Stroke {
            brush: brush.into(),
            width: 1.0,
            width_var: None,
            join: mastik_core::kurbo::Join::Miter,
            cap: mastik_core::kurbo::Cap::Butt,
            dashes: Vec::new(),
            dash_offset: 0.0,
            sides: Default::default(),
            miter_limit: 4.0,
            dash_fit: false,
            align: StrokeAlign::Center,
            visible,
            ..Default::default()
        }
    }

    /// A visible fill or stroke whose picture is gone marks the row; a hidden paint
    /// or a layer with no picture never does.
    #[test]
    fn a_layer_is_marked_for_any_visible_paint_whose_picture_is_gone() {
        // An empty store: every reference is unresolvable (§15 D179).
        let store = mastik_render::ImageStore::new();
        let missing = || image_brush(ImageId("gone".into()));
        let solid = || Brush::Solid(Color::BLACK);

        let (doc, id) = node_with(vec![fill(missing(), true)], Vec::new());
        assert!(
            picture_missing(&store, doc.get(id).unwrap()),
            "a visible image fill with no pixels has to mark the row"
        );

        let (doc, id) = node_with(vec![fill(solid(), true)], vec![stroke(missing(), true)]);
        assert!(
            picture_missing(&store, doc.get(id).unwrap()),
            "a border painted with a missing picture is as broken as a middle"
        );

        let (doc, id) = node_with(vec![fill(missing(), false)], Vec::new());
        assert!(
            !picture_missing(&store, doc.get(id).unwrap()),
            "a hidden fill draws nothing, so there is nothing missing to say"
        );

        let (doc, id) = node_with(vec![fill(solid(), true)], vec![stroke(solid(), true)]);
        assert!(
            !picture_missing(&store, doc.get(id).unwrap()),
            "a layer with no picture on it must never wear the warning"
        );
    }

    /// A codec with a waker whose wake is ignored: stills decode off the frame
    /// and stay pending until a later `prepare`.
    struct Waking;

    impl mastik_render::video::VideoCodec for Waking {
        fn open(
            &self,
            _: std::sync::Arc<[u8]>,
        ) -> Option<Box<dyn mastik_render::video::VideoFeed>> {
            None
        }
        fn waker(&self) -> Option<mastik_render::video::Waker> {
            Some(std::sync::Arc::new(|| {}))
        }
    }

    /// A picture still decoding off the frame is not marked missing: the canvas
    /// draws it as nothing yet, not as the placeholder.
    /// flip: `picture_missing` without its `pending` term → fails at "pending".
    #[test]
    fn a_picture_still_decoding_is_not_marked_missing() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encode");
        let pic = ImageId("pic".into());
        let (mut doc, id) = node_with(vec![fill(image_brush(pic.clone()), true)], Vec::new());
        doc.apply(&Transaction(vec![Operation::AddImage {
            id: pic.clone(),
            entry: mastik_core::ImageEntry {
                source: mastik_core::image::ImageSource::Embedded(png.into()),
                format: mastik_core::image::ImageFormat::Png,
                width: 4,
                height: 4,
            },
        }]))
        .expect("the picture");
        let mut store = mastik_render::ImageStore::new().with_video(std::sync::Arc::new(Waking));
        store.prepare(&doc);
        assert!(store.pending(&pic), "fixture: decoding off the frame");
        assert!(!picture_missing(&store, doc.get(id).unwrap()), "pending");
        store.settle_opens();
        assert!(
            !picture_missing(&store, doc.get(id).unwrap()),
            "and once held"
        );
    }
}

#[cfg(test)]
mod subtract_base_tests {
    use super::subtract_base;
    use mastik_core::kurbo::{RoundedRectRadii, Size};
    use mastik_core::{BoolOp, Document, IdSource, NodeId, NodeKind, build};

    /// Two rects under the root, then `build::boolean` over them with `op` and
    /// `key`; returns the operands in child order, bottom first.
    fn boolean_of_two(op: BoolOp, key: Option<usize>) -> (Document, Vec<NodeId>, Vec<NodeId>) {
        let mut ids = IdSource::new(23);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let mut made = Vec::new();
        for i in 0..2 {
            let id = ids.mint();
            doc.apply(&mastik_core::Transaction(vec![
                mastik_core::Operation::CreateNode {
                    id,
                    parent: root,
                    index: i,
                    kind: NodeKind::Rect {
                        size: Size::new(10.0, 10.0),
                        corner_radii: RoundedRectRadii::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: None,
                    name: None,
                },
            ]))
            .expect("a rect");
            made.push(id);
        }
        let (tx, container) = build::boolean(
            &doc,
            &mastik_core::Resolved::rebuild(&doc),
            &mut ids,
            &made,
            op,
            key.map(|k| made[k]),
        )
        .expect("a boolean");
        doc.apply(&tx).expect("apply the boolean");
        let operands = doc
            .get(container)
            .expect("the container")
            .children()
            .to_vec();
        (doc, operands, made)
    }

    /// The bottom operand of a `Subtract` is the base, and only that one (§15 D113);
    /// the operand above it is the discriminating assertion.
    #[test]
    fn only_the_bottom_operand_of_a_subtract_is_the_base() {
        let (doc, operands, _) = boolean_of_two(BoolOp::Subtract, None);
        assert_eq!(operands.len(), 2, "the fixture built {operands:?}");
        assert!(
            subtract_base(&doc, doc.get(operands[0]).unwrap()),
            "the bottom operand is the shape being cut into"
        );
        assert!(
            !subtract_base(&doc, doc.get(operands[1]).unwrap()),
            "the operand above it is what cuts, not what is cut"
        );
    }

    /// The other three operations fold commutatively, so there is no base to name;
    /// Union stands in for all three.
    #[test]
    fn a_union_has_no_base_to_mark() {
        let (doc, operands, _) = boolean_of_two(BoolOp::Union, None);
        assert!(
            operands
                .iter()
                .all(|id| !subtract_base(&doc, doc.get(*id).unwrap())),
            "a union marked one of its operands"
        );
    }

    /// The key layer is the base, having been moved to the bottom, so the mark
    /// travels with the designation; asserted by identity, not position.
    #[test]
    fn designating_the_key_moves_the_mark_with_it() {
        let (_, plain_ops, plain_made) = boolean_of_two(BoolOp::Subtract, None);
        assert_eq!(
            plain_ops[0], plain_made[0],
            "with no key the bottom of the z-order is already the base"
        );
        let (doc, operands, made) = boolean_of_two(BoolOp::Subtract, Some(1));
        assert_eq!(
            operands[0], made[1],
            "the designated layer should have gone to the bottom"
        );
        assert!(subtract_base(&doc, doc.get(made[1]).unwrap()));
        assert!(
            !subtract_base(&doc, doc.get(made[0]).unwrap()),
            "the shape that was the base without a key must not still be one"
        );
    }

    /// A shape with no boolean over it is nobody's operand, and the root has no
    /// parent to ask at all.
    #[test]
    fn a_loose_shape_and_the_root_are_never_a_base() {
        let (mut doc, _, _) = boolean_of_two(BoolOp::Subtract, None);
        let root_id = doc.first_page();
        assert!(
            !subtract_base(&doc, doc.get(root_id).unwrap()),
            "the root has no parent"
        );
        // First child of a container, as a base is, and a base of nothing.
        let mut ids = IdSource::new(99);
        let loose = ids.mint();
        doc.apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::CreateNode {
                id: loose,
                parent: root_id,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
        ]))
        .expect("a loose rect");
        assert!(
            !subtract_base(&doc, doc.get(loose).unwrap()),
            "a first child of the root is not the base of anything"
        );
    }
}

#[cfg(test)]
mod badge_ink_tests {
    use super::*;

    /// The ink height of a laid-out string, in points, from the tight glyph bitmap
    /// (`uv_rect`) rather than the galley's line box.
    fn ink_height(ctx: &egui::Context, s: &str, font: egui::FontId) -> f32 {
        let galley = ctx.fonts_mut(|f| f.layout_no_wrap(s.to_string(), font, egui::Color32::WHITE));
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for row in &galley.rows {
            for g in &row.row.glyphs {
                if g.uv_rect.size.y <= 0.0 {
                    continue;
                }
                lo = lo.min(g.uv_rect.offset.y);
                hi = hi.max(g.uv_rect.offset.y + g.uv_rect.size.y);
            }
        }
        hi - lo
    }

    /// Every glyph badge, at its own size, inks as tall as the worded badge across
    /// four display scalings. A new badge belongs in the loop with a measured size.
    /// flip: `BADGE_BASE` at 10 → fails at 1.5×.
    #[test]
    fn the_base_badge_inks_as_tall_as_the_worded_one() {
        for ppp in [1.0_f32, 1.25, 1.5, 2.0] {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let mut input = egui::RawInput::default();
            let vp = input.viewport_id;
            input
                .viewports
                .get_mut(&vp)
                .unwrap()
                .native_pixels_per_point = Some(ppp);
            let _ = ctx.run_ui(input, |_| {});

            let word = ink_height(
                &ctx,
                "800 × 600",
                egui::FontId::proportional(crate::ui::CAPTION_PT),
            );
            // Half a point either way, or one device row for the mirror glyph,
            // which at 1.25× snaps to 8.0 or 9.6 about the word's 8.8.
            for (name, badge, size, tol) in [
                ("diamond", icon::DIAMOND, BADGE_BASE, 0.51),
                ("property-bound", icon::PROPERTY_BOUND, BADGE_BOUND, 0.51),
                ("mask", icon::MASK, BADGE_MASK, 0.51),
                ("flip-horizontal", icon::FLIP_HORIZONTAL, BADGE_MIRROR, 0.81),
                ("radial-symmetry", icon::RADIAL_SYMMETRY, BADGE_RADIAL, 0.81),
            ] {
                let glyph = ink_height(&ctx, badge, theme::icon_font(size));
                assert!(
                    (glyph - word).abs() <= tol,
                    "at {ppp}× the {name} glyph inks {glyph:.2} at {size} against \
                     the word's {word:.2}"
                );
            }
        }
    }
}

#[cfg(test)]
mod name_limit_tests {
    use super::*;

    fn limit(lock: Option<f32>, eye: Option<(f32, bool)>, badge: Option<f32>, mark: bool) -> f32 {
        name_limit(NameLimit {
            row_right: 290.0,
            mark,
            lock,
            eye,
            badge_left: badge,
        })
    }

    /// The name's room ends short of the leftmost thing on the row's right, and a
    /// point inside the row when nothing is there.
    #[test]
    fn the_name_stops_short_of_the_rows_right_hand_end() {
        assert_eq!(
            limit(None, None, None, false),
            289.0,
            "a point inside the row"
        );
        assert_eq!(limit(None, None, None, true), 290.0 - MARK_SLOT);
        assert_eq!(limit(None, None, Some(240.0), false), 240.0 - NAME_CLEAR);
        let eye = 253.0;
        assert_eq!(
            limit(Some(276.0), Some((eye, false)), None, false),
            eye - ICON_PT / 2.0 - NAME_CLEAR,
            "the eye, left of the lock"
        );
        assert_eq!(
            limit(None, Some((eye, true)), None, false),
            eye - BOUND_EYE.x / 2.0 - NAME_CLEAR,
            "the bound eye's capsule"
        );
    }

    /// A long name is clipped where its cover turns solid, so none of its ink
    /// reaches under the cover's rounded right corners at the panel's edge.
    ///
    /// flip: the name painted on the row's painter rather than the clipped one →
    /// fails at "clipped short of the size".
    #[test]
    fn a_long_name_is_clipped_where_its_cover_turns_solid() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        app.view = crate::app::View::Editor;
        let frame = app.session.doc.get(app.session.page).unwrap().children()[0];
        let long = "Ko-padel — Home with a name far too long for the pane";
        assert!(app.session.commit(mastik_core::Transaction(vec![
            mastik_core::Operation::SetName {
                id: frame,
                name: long.into(),
            }
        ])));
        let mut kitten = eframe::Frame::_new_kittest();
        let mut out = None;
        for _ in 0..4 {
            out = Some(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1320.0, 820.0),
                    )),
                    ..Default::default()
                },
                |ui| eframe::App::ui(&mut app, ui, &mut kitten),
            ));
        }
        let out = out.expect("drawn");
        let text = |f: &dyn Fn(&str) -> bool| {
            out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if f(t.galley.text()) => Some((c.clip_rect, t)),
                _ => None,
            })
        };
        let (clip, name) = text(&|t| t == long).expect("the name is drawn");
        let (_, size) = text(&|t| t.contains(" × ")).expect("the frame's size is drawn");
        let size_left = size.visual_bounding_rect().left();
        assert!(
            name.visual_bounding_rect().right() > size_left,
            "the fixture: the name runs on under the size"
        );
        assert!(
            clip.right() < size_left,
            "clipped short of the size: the name's clip ends at {}, the size starts at \
             {size_left}",
            clip.right()
        );
    }

    /// A long frame name is drawn whole, running on under the frame's size, which
    /// sits on the row's own ground painted over the name; Shift+wheel scrolls the
    /// name sideways while the size stays at the panel's edge.
    /// flip: `layers_row` without its `cover_row_end` → fails at "covered";
    /// `ScrollArea::vertical` for the tree → fails at "scrolled sideways"; a floor of
    /// offset + view on the tree's width → fails at "no further than the longest name";
    /// the tint painted on the whole row → fails at "the tint stays". The band read
    /// off the content's clip rect does not bite: headless, the panel's clip caps
    /// egui's widening of it, so this frame shows no gap between the two.
    #[test]
    fn a_long_frame_name_is_whole_and_scrolls_under_its_size() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        app.view = crate::app::View::Editor;
        let frame = app.session.doc.get(app.session.page).unwrap().children()[0];
        let long = "Ko-padel — Home with a name far too long for the pane";
        assert!(app.session.commit(mastik_core::Transaction(vec![
            mastik_core::Operation::SetName {
                id: frame,
                name: long.into(),
            }
        ])));
        let mut kitten = eframe::Frame::_new_kittest();
        let mut pass = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let time = ctx.input(|i| i.time) + 0.1;
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1320.0, 820.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| eframe::App::ui(app, ui, &mut kitten),
            );
            out.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>()
        };
        let text_at = |shapes: &[egui::Shape], f: &dyn Fn(&str) -> bool| {
            shapes
                .iter()
                .position(|s| matches!(s, egui::Shape::Text(t) if f(t.galley.text())))
        };
        let rect_of = |s: &egui::Shape| match s {
            egui::Shape::Text(t) => t.visual_bounding_rect(),
            _ => unreachable!(),
        };
        let is_size =
            |t: &str| t.contains(" × ") && t.chars().next().is_some_and(|c| c.is_ascii_digit());
        let mut shapes = Vec::new();
        for _ in 0..4 {
            shapes = pass(&mut app, vec![]);
        }
        let n = text_at(&shapes, &|t| t == long).expect("the whole name is drawn");
        let s = text_at(&shapes, &is_size).expect("the frame's size is drawn");
        let (name, size) = (rect_of(&shapes[n]), rect_of(&shapes[s]));
        assert!(
            name.right() > size.left(),
            "the fixture: the name runs on under the size ({} past {})",
            name.right(),
            size.left()
        );
        assert!(
            shapes[n..s]
                .iter()
                .any(|sh| matches!(sh, egui::Shape::Rect(r)
                if r.fill == color::panel()
                    && r.rect.left() <= size.left() - NAME_CLEAR
                    && r.rect.right() >= size.right())),
            "covered: the row's ground lies between the name and its size"
        );

        // Hovered before any scroll: the tint and the eye to hold still against.
        let hover_tint = |shapes: &[egui::Shape]| {
            shapes.iter().find_map(|s| match s {
                egui::Shape::Rect(r)
                    if r.fill == color::hover() && r.rect.y_range().contains(name.center().y) =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
        };
        pass(
            &mut app,
            vec![egui::Event::PointerMoved(name.left_center())],
        );
        for _ in 0..3 {
            shapes = pass(&mut app, vec![]);
        }
        let tint = hover_tint(&shapes).expect("hovered, the row is tinted");
        let eye = rect_of(&shapes[text_at(&shapes, &|t| t == icon::EYE).expect("the eye")]);

        let wheel = |dx: f32| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dx),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::SHIFT,
        };
        pass(&mut app, vec![wheel(-60.0)]);
        // Off the row, or it shows its eye and lock in place of the size.
        pass(&mut app, vec![egui::Event::PointerGone]);
        for _ in 0..3 {
            shapes = pass(&mut app, vec![]);
        }
        let moved = rect_of(&shapes[text_at(&shapes, &|t| t == long).expect("still drawn")]);
        let stayed = rect_of(&shapes[text_at(&shapes, &is_size).expect("the size")]);
        assert!(
            moved.left() < name.left() - 10.0,
            "scrolled sideways: the name starts at {} after {}",
            moved.left(),
            name.left()
        );
        assert_eq!(
            stayed.left(),
            size.left(),
            "the size stays at the panel's edge"
        );

        // Hovered at the far end of the scroll, the tint and the eye are where they
        // were before it: pinned to the view, not to the row scrolling under them.
        pass(
            &mut app,
            vec![egui::Event::PointerMoved(name.left_center())],
        );
        pass(&mut app, vec![wheel(-2000.0)]);
        for _ in 0..3 {
            shapes = pass(&mut app, vec![]);
        }
        let far = rect_of(&shapes[text_at(&shapes, &|t| t == long).expect("still drawn")]);
        assert!(
            far.left() < moved.left(),
            "the fixture: scrolled on past {} to {}",
            moved.left(),
            far.left()
        );
        assert_eq!(hover_tint(&shapes), Some(tint), "the tint stays in view");
        let far_eye = rect_of(&shapes[text_at(&shapes, &|t| t == icon::EYE).expect("the eye")]);
        assert_eq!(far_eye, eye, "the eye stays at the panel's edge");
        pass(&mut app, vec![egui::Event::PointerGone]);

        // The scroll reaches no further than the longest name in view: shortened,
        // the name fits and the view comes back, rather than holding empty room.
        let short = "Ko-padel";
        assert!(app.session.commit(mastik_core::Transaction(vec![
            mastik_core::Operation::SetName {
                id: frame,
                name: short.into(),
            }
        ])));
        for _ in 0..3 {
            shapes = pass(&mut app, vec![]);
        }
        let back = rect_of(&shapes[text_at(&shapes, &|t| t == short).expect("the short name")]);
        assert_eq!(
            back.left(),
            name.left(),
            "no further than the longest name: the short one starts where the long one did"
        );
    }
}

#[cfg(test)]
mod row_target_tests {
    use super::{CONTROL_HIT, RowHit, RowTargets};

    /// A row with all three controls out, at plausible x's.
    fn full() -> RowTargets {
        RowTargets {
            caret: Some(11.0),
            eye: Some(163.0),
            lock: Some(186.0),
        }
    }

    /// A control the row is not drawing does not answer, for press or hover (§15 D246).
    #[test]
    fn a_control_the_row_is_not_drawing_is_not_a_target() {
        let bare = RowTargets {
            caret: None,
            eye: None,
            lock: Some(186.0),
        };
        assert_eq!(bare.at(11.0), None, "a childless row has no caret to press");
        assert_eq!(
            bare.at(163.0),
            None,
            "a row showing no eye has no eye to press"
        );
        assert_eq!(bare.at(186.0), Some(RowHit::Lock));
    }

    /// The band is `CONTROL_HIT` either side and nothing beyond it, asserted at the
    /// edge and a hair past it.
    #[test]
    fn the_band_reaches_control_hit_either_side_and_stops() {
        let t = full();
        for d in [-CONTROL_HIT, -CONTROL_HIT + 0.5, 0.0, CONTROL_HIT] {
            assert_eq!(t.at(163.0 + d), Some(RowHit::Eye), "at offset {d}");
        }
        for d in [-CONTROL_HIT - 0.1, CONTROL_HIT + 0.1] {
            assert_ne!(t.at(163.0 + d), Some(RowHit::Eye), "at offset {d}");
        }
    }

    /// Where two bands overlap, the caret wins, the same for hover and press.
    #[test]
    fn overlapping_bands_resolve_the_press_order() {
        let together = RowTargets {
            caret: Some(160.0),
            eye: Some(163.0),
            lock: Some(186.0),
        };
        assert_eq!(together.at(161.0), Some(RowHit::Caret));
    }
}

/// §15 D784 — a faded picture's row thumbnail is faded, and the row's own dimming
/// is a second multiplier rather than a competing one.
#[cfg(test)]
mod thumb_tint_tests {
    use super::*;

    /// An image brush at `alpha`; the `ImageId` need not name anything drawable, as
    /// the tint is computed before the thumbnail cache is asked.
    fn faded(alpha: f32) -> mastik_core::ImageBrush {
        let mastik_core::Brush::Image(mut img) =
            mastik_core::image::image_brush(mastik_core::ImageId("a".repeat(64)))
        else {
            unreachable!("image_brush builds an image brush")
        };
        img.sampler.alpha = alpha;
        img
    }

    /// A 30% picture fades its row thumbnail: "not opaque" is asserted before the
    /// exact value.
    #[test]
    fn a_faded_picture_fades_its_row_thumbnail() {
        let faint = thumb_tint(false, Some(&faded(0.3)));
        assert_ne!(
            faint,
            egui::Color32::WHITE,
            "a 30% picture drew an opaque thumbnail — the defect this test is for"
        );
        assert_eq!(faint, egui::Color32::WHITE.gamma_multiply(0.3));
        assert_eq!(
            thumb_tint(false, Some(&faded(1.0))),
            egui::Color32::WHITE,
            "and an opaque picture is still the identity multiplier, not a fade"
        );
        assert_eq!(
            thumb_tint(false, None),
            egui::Color32::WHITE,
            "a row with no picture at all is untinted"
        );
    }

    /// The two multipliers compose; a `match` answering dimming or alpha is wrong
    /// only where both are true.
    /// flip: ignore the picture → fails here at `102 vs 102` (and the test above);
    /// fold the alpha into the undimmed arm only → fails only here.
    #[test]
    fn dimming_and_a_faded_picture_compose_rather_than_one_winning() {
        let dim_only = thumb_tint(true, None);
        let faint_only = thumb_tint(false, Some(&faded(0.3)));
        let both = thumb_tint(true, Some(&faded(0.3)));
        assert!(
            both.a() < dim_only.a(),
            "a hidden layer's 30% picture must be fainter than dimming alone \
             ({} vs {})",
            both.a(),
            dim_only.a()
        );
        assert!(
            both.a() < faint_only.a(),
            "…and fainter than the fade alone ({} vs {})",
            both.a(),
            faint_only.a()
        );
    }

    /// `alpha` is not range-checked by the loader (`Brush::is_finite` asks
    /// only that it is finite), so an out-of-range one is clamped, not a wrap.
    /// Coverage finding: green if `thumb_tint` ignores the picture, as both sides
    /// collapse to `WHITE`; the tests above pin that decision.
    #[test]
    fn an_out_of_range_alpha_is_clamped_at_both_ends() {
        assert_eq!(
            thumb_tint(false, Some(&faded(-3.0))),
            thumb_tint(false, Some(&faded(0.0))),
            "a negative alpha reads as fully transparent, not as a wrap"
        );
        assert_eq!(
            thumb_tint(false, Some(&faded(1e30))),
            egui::Color32::WHITE,
            "and an enormous one is opaque rather than an overflowed tint"
        );
    }
}

/// The rows' component marks for what a row's **children** differ in — a removed
/// child, an order changed, a layer of the instance's own (§15 D981 (e), D1003
/// (9)).
#[cfg(test)]
mod row_mark_tests {
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

    /// Main frame `m` holding rects `a` and `b`, and an instance `i` of it, made
    /// through the app's own *Create component* and *Duplicate*; and `i`'s two
    /// copies, in its child order.
    fn instance(ctx: &egui::Context) -> (MastikApp, NodeId, [NodeId; 2]) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0xD4D);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [m, a, b] = [(); 3].map(|_| ids.mint());
        let create = |id, parent, kind| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: None,
            name: None,
        };
        let rect = || NodeKind::Rect {
            size: Size::new(10.0, 10.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            create(
                m,
                root,
                NodeKind::Artboard {
                    size: Size::new(100.0, 100.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
            ),
            create(a, m, rect()),
            create(b, m, rect()),
        ]))
        .expect("a frame holding two rects");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(m);
        app.create_component();
        app.duplicate_selection();
        let i = app.session.selection.single().expect("the instance");
        assert_eq!(app.session.doc.get(i).unwrap().link(), Some(m));
        let kids = app.session.doc.get(i).unwrap().children().to_vec();
        assert_eq!(kids.len(), 2, "the fixture: two copies");
        app.session.selection.clear();
        (app, i, [kids[0], kids[1]])
    }

    /// The panel's dots and local marks over three passes: a dot is
    /// `ui::painted_override_dots`' 2pt muted circle, a local mark the
    /// `icon::INSTANCE_LOCAL` glyph every surface wears for it, no wider than its slot.
    fn marks(app: &mut MastikApp, ctx: &egui::Context) -> (usize, usize) {
        let mut out = None;
        for _ in 0..3 {
            out = Some(ctx.run_ui(Default::default(), |ui| app.layers_tree(ui)));
        }
        let out = out.expect("drawn");
        fn walk(s: &egui::Shape, locals: &mut usize) {
            match s {
                egui::Shape::Text(t) if t.galley.text() == crate::theme::icon::INSTANCE_LOCAL => {
                    assert!(
                        t.galley.size().x <= super::MARK_SLOT + 2.0,
                        "the local mark fits its slot: {}",
                        t.galley.size().x
                    );
                    *locals += 1;
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, locals)),
                _ => {}
            }
        }
        let mut locals = 0;
        for s in &out.shapes {
            walk(&s.shape, &mut locals);
        }
        (crate::ui::painted_override_dots(&out).len(), locals)
    }

    /// A parent whose children differ carries the dot, expanded or collapsed, with
    /// a tooltip naming what (§15 D1003 (9)): a copy deleted, then two copies
    /// swapped. The tooltip is asserted on `child_drift_tip`, as its ink never
    /// arrives headless.
    /// flip: drop `children.any()` from the expanded arm of the row's mark → fails
    /// at "expanded: the parent of a removed child" with 0.
    #[test]
    fn a_parent_whose_children_differ_carries_the_dot_expanded_or_collapsed() {
        let ctx = crate::theme::test_context();

        let (mut app, i, [ca, _]) = instance(&ctx);
        assert_eq!(marks(&mut app, &ctx), (0, 0), "an untouched instance");
        assert!(
            app.session
                .commit(Transaction(vec![Operation::DeleteNode { id: ca }]))
        );
        assert_eq!(
            marks(&mut app, &ctx).0,
            1,
            "expanded: the parent of a removed child"
        );
        assert_eq!(
            super::child_drift_tip(app.child_drift_of(i)).as_deref(),
            Some("1 removed")
        );
        app.layers.collapsed.insert(i);
        assert_eq!(marks(&mut app, &ctx).0, 1, "collapsed: the same dot");

        let (mut app, i, [ca, cb]) = instance(&ctx);
        assert!(app.session.commit(Transaction(vec![
            Operation::Reorder { id: ca, index: 1 },
            Operation::Reorder { id: cb, index: 0 },
        ])));
        assert_eq!(
            app.session.doc.get(i).unwrap().children(),
            &[cb, ca],
            "the fixture: swapped"
        );
        assert_eq!(
            marks(&mut app, &ctx).0,
            1,
            "expanded: the parent of reordered children"
        );
        assert_eq!(
            super::child_drift_tip(app.child_drift_of(i)).as_deref(),
            Some("order changed")
        );
        app.layers.collapsed.insert(i);
        assert_eq!(marks(&mut app, &ctx).0, 1, "collapsed: the same dot");
    }

    /// A row's mark steps aside while the row is hovered, and is back once the
    /// pointer leaves.
    ///
    /// flip: the mark drawn whatever `hovered` says → fails at "hovered: no dot".
    #[test]
    fn a_rows_mark_steps_aside_while_the_row_is_hovered() {
        let ctx = crate::theme::test_context();
        let (mut app, _, [ca, _]) = instance(&ctx);
        assert!(
            app.session
                .commit(Transaction(vec![Operation::DeleteNode { id: ca }]))
        );
        let pass = |app: &mut MastikApp, events: Vec<egui::Event>| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| app.layers_tree(ui),
            )
        };
        let mut out = pass(&mut app, vec![]);
        for _ in 0..2 {
            out = pass(&mut app, vec![]);
        }
        let dots = crate::ui::painted_override_dots(&out);
        assert_eq!(dots.len(), 1, "the fixture: one dot");
        for _ in 0..3 {
            out = pass(&mut app, vec![egui::Event::PointerMoved(dots[0])]);
        }
        assert!(
            crate::ui::painted_override_dots(&out).is_empty(),
            "hovered: no dot"
        );
        for _ in 0..3 {
            out = pass(&mut app, vec![egui::Event::PointerGone]);
        }
        assert_eq!(
            crate::ui::painted_override_dots(&out).len(),
            1,
            "unhovered: the dot is back"
        );
    }

    /// Every mark has a tooltip: a local layer's, an override's count, a folded
    /// row's drift, and a parent's child drift first.
    /// flip: `mark_tip` answering only `child_drift_tip` → fails at "a local layer".
    #[test]
    fn every_row_mark_has_its_words() {
        let none = mastik_core::reset::ChildDrift::default();
        assert_eq!(
            super::mark_tip(Some(super::RowMark::Local), none, 0).as_deref(),
            Some("Local to this instance — not in the main"),
            "a local layer"
        );
        assert_eq!(
            super::mark_tip(Some(super::RowMark::Override), none, 2).as_deref(),
            Some("2 overrides of its main")
        );
        assert_eq!(
            super::mark_tip(Some(super::RowMark::Override), none, 0).as_deref(),
            Some("Something inside differs from its main")
        );
        assert_eq!(super::mark_tip(None, none, 0), None);
    }

    /// A main's or an instance's row wears the hexagon, never its picture's
    /// thumbnail (§15 D981), asked of `wears_thumbnail` as a headless app decodes
    /// no texture.
    /// flip: `wears_thumbnail` answering `true` → fails at "a main".
    #[test]
    fn a_component_row_wears_the_hexagon_not_its_thumbnail() {
        assert!(!super::wears_thumbnail(Some(true)), "a main");
        assert!(!super::wears_thumbnail(Some(false)), "an instance");
        assert!(super::wears_thumbnail(None), "a plain picture layer");
    }

    /// The tooltip names both a removal and a changed order.
    #[test]
    fn the_childrens_tooltip_names_both() {
        let d = mastik_core::reset::ChildDrift {
            removed: 1,
            order: true,
        };
        assert_eq!(
            super::child_drift_tip(d).as_deref(),
            Some("1 removed · order changed")
        );
        assert_eq!(super::child_drift_tip(Default::default()), None);
    }

    /// A collapsed instance's dot is for anything inside differing — a layer of its
    /// own or a removed child, not only a field override (§15 D981 (e)).
    /// flip: narrow the collapsed arm's condition to `d.fields > 0` → fails at
    /// "collapsed: a layer of the instance's own" with `(0, 0)`, and at the collapsed
    /// half of the test above.
    #[test]
    fn a_collapsed_instance_marks_a_local_layer_and_a_removed_child() {
        let ctx = crate::theme::test_context();

        let (mut app, i, _) = instance(&ctx);
        let extra = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: extra,
            parent: i,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(4.0, 4.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }])));
        app.layers.collapsed.insert(i);
        assert_eq!(
            marks(&mut app, &ctx),
            (1, 0),
            "collapsed: a layer of the instance's own"
        );

        let (mut app, i, [ca, _]) = instance(&ctx);
        assert!(
            app.session
                .commit(Transaction(vec![Operation::DeleteNode { id: ca }]))
        );
        app.layers.collapsed.insert(i);
        assert_eq!(marks(&mut app, &ctx), (1, 0), "collapsed: a removed child");
    }
}

#[cfg(test)]
mod bound_eye_tests {
    //! A bound layer's eye in the capsule, and a worded badge clear of a resting
    //! eye (§15 D1060).
    use super::*;

    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::variable::{Cell, VarKind, Variable};

    /// One frame of the tree, 300 wide, with the pointer nowhere.
    fn frame(app: &mut MastikApp, ctx: &egui::Context) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(300.0, 600.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.layers_tree(ui))
    }

    /// Every filled rect and every text galley the frame painted.
    fn painted(out: &egui::FullOutput) -> (Vec<egui::Rect>, Vec<(String, egui::Rect)>) {
        fn walk(s: &egui::Shape, r: &mut Vec<egui::Rect>, t: &mut Vec<(String, egui::Rect)>) {
            match s {
                egui::Shape::Rect(x) if x.fill.a() > 0 => r.push(x.rect),
                egui::Shape::Text(x) => t.push((
                    x.galley.text().to_string(),
                    x.galley.rect.translate(x.pos.to_vec2()),
                )),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, r, t)),
                _ => {}
            }
        }
        let (mut r, mut t) = (Vec::new(), Vec::new());
        for s in &out.shapes {
            walk(&s.shape, &mut r, &mut t);
        }
        (r, t)
    }

    /// A headless app holding one 40×40 frame at the root, hidden or not, and a
    /// true boolean variable `on`.
    fn app_with_a_frame(
        ctx: &egui::Context,
        hidden: bool,
    ) -> (MastikApp, NodeId, mastik_core::VarId) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0xBE);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let f = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: f,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(40.0, 40.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetVisible {
                id: f,
                visible: !hidden,
            },
        ]))
        .expect("a frame");
        app.session.adopt_document(doc, None);
        let mode = app.session.ids.mint_mode();
        let on = app.session.ids.mint_var();
        assert!(app.commit_edit(Transaction(vec![
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: mastik_core::variable::Mode {
                    id: mode,
                    name: "Light".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: on,
                    name: "state/on".into(),
                    kind: VarKind::Boolean,
                    cells: [(mode, Cell::Boolean(true))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ])));
        (app, f, on)
    }

    /// The capsule's rect: 22×18 on the row.
    fn capsules(out: &egui::FullOutput) -> usize {
        painted(out)
            .0
            .iter()
            .filter(|r| r.size() == BOUND_EYE)
            .count()
    }

    /// A bound layer's eye stays drawn in the capsule; an unbound one at rest draws
    /// neither.
    /// flip: `show_eye` without `|| bound_eye` → fails at "bound: the capsule".
    #[test]
    fn a_bound_layers_eye_rests_in_the_capsule() {
        let ctx = crate::theme::test_context();
        let (mut app, f, on) = app_with_a_frame(&ctx, false);
        let _ = frame(&mut app, &ctx);
        assert_eq!(capsules(&frame(&mut app, &ctx)), 0, "unbound: no capsule");
        let ops = mastik_core::build::bind_visible_ops(&app.session.doc, f, on);
        assert!(app.commit_edit(Transaction(ops)));
        assert_eq!(app.session.doc.get(f).unwrap().visible_var(), Some(on));
        let _ = frame(&mut app, &ctx);
        assert_eq!(capsules(&frame(&mut app, &ctx)), 1, "bound: the capsule");
    }

    /// A frame's worded size ends before a resting eye (a hidden frame's eye is
    /// drawn at rest).
    /// flip: the badge's `right` back to `rect.right() - edge` → fails at "the size
    /// ends before the eye".
    #[test]
    fn a_worded_badge_ends_before_a_resting_eye() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app_with_a_frame(&ctx, true);
        let _ = frame(&mut app, &ctx);
        let (_, texts) = painted(&frame(&mut app, &ctx));
        let at = |s: &str| {
            texts
                .iter()
                .find(|(t, _)| t == s)
                .unwrap_or_else(|| panic!("{s:?} painted: {texts:?}"))
                .1
        };
        let size = at("40 × 40");
        let eye = at(icon::EYE_SLASH);
        assert!(
            size.right() <= eye.left(),
            "the size ends before the eye: {size:?} against {eye:?}"
        );
    }
}
