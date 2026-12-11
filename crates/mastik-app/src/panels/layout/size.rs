//! Sizing modes: how a W, H, basis or limit is set, which modes a layer is
//! offered, the size field whose unit is that menu, and the conversions a mode
//! picked from it writes.

use super::*;

/// How a W or H — or a basis, or a limit — is set: CSS's four ways of saying a
/// size, and for W or H alone `aspect-ratio`, the side sized from the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SizeMode {
    Px,
    Percent,
    Auto,
    FitContent,
    Ratio,
}

impl SizeMode {
    /// The mode as the field's unit shows it: lower case, as `px` and `%` are — a
    /// unit beside a number, not a label.
    pub(crate) fn word(self) -> &'static str {
        match self {
            SizeMode::Px => "px",
            SizeMode::Percent => "%",
            SizeMode::Auto => "auto",
            SizeMode::FitContent => "fit content",
            SizeMode::Ratio => "ratio",
        }
    }

    /// The mode as the unit's menu lists it — the units as they are, the two
    /// keywords in sentence case.
    fn label(self) -> &'static str {
        match self {
            SizeMode::Px => "px",
            SizeMode::Percent => "%",
            SizeMode::Auto => "Auto",
            SizeMode::FitContent => "Fit content",
            SizeMode::Ratio => "Ratio",
        }
    }

    fn describe(self) -> &'static str {
        match self {
            SizeMode::Px => "fixed size",
            SizeMode::Percent => "of the container",
            SizeMode::Auto => "size to content",
            SizeMode::FitContent => "size to content",
            SizeMode::Ratio => "from the other side",
        }
    }
}

/// The modes a W or H field offers for a layer of `kind` — **only those that mean
/// something different for it**.
///
/// `container::style_of` tells only three of CSS's four apart, and which two it
/// merges depends on the kind: a **frame**'s `auto` is its stored size (`px`); a
/// **group with a layout** has no stored size, so `auto` and `fit-content` both hug;
/// a **shape** is sized by its own geometry. So a frame offers `px` and, with a
/// layout to hug, `fit-content`; a group with a layout `px` and `auto`; a shape only
/// `px`. `%` joins any that is `laid_out` and can resize (`container::can_stretch`,
/// or the group's box), and *Ratio* any whose size is stored
/// (`container::holds_ratio`). **Fewer than two means no menu at all.**
pub(crate) fn size_modes(kind: &NodeKind, has_display: bool, laid_out: bool) -> Vec<SizeMode> {
    let mut modes = vec![SizeMode::Px];
    let resizable = match kind {
        NodeKind::Artboard { .. } => {
            if has_display {
                modes.push(SizeMode::FitContent);
            }
            true
        }
        NodeKind::Group if has_display => {
            modes.push(SizeMode::Auto);
            true
        }
        k => container::can_stretch(k),
    };
    if laid_out && resizable {
        modes.push(SizeMode::Percent);
    }
    if container::holds_ratio(kind) {
        modes.push(SizeMode::Ratio);
    }
    modes
}

/// The mode W (`horizontal`) or H shows for a layer of `kind` with `item`:
/// *Ratio* on the side its aspect ratio derives, else [`size_mode_of`].
pub(crate) fn side_mode(kind: &NodeKind, item: &LayoutItem, horizontal: bool) -> SizeMode {
    let side = if horizontal {
        container::RatioSide::Width
    } else {
        container::RatioSide::Height
    };
    match item.aspect_ratio {
        Some(r) if r.side == side => SizeMode::Ratio,
        _ => size_mode_of(kind, if horizontal { item.width } else { item.height }),
    }
}

/// The mode a stored W or H `d` shows as, for a layer of `kind` — [`size_modes`]'
/// merges read back: a frame's or a shape's `auto` is its stored size, `px`; a
/// group's `fit-content` hugs exactly as its `auto` does.
pub(crate) fn size_mode_of(kind: &NodeKind, d: Dimension) -> SizeMode {
    match (kind, d) {
        (_, Dimension::Percent(_)) => SizeMode::Percent,
        (NodeKind::Group, Dimension::Px(_)) => SizeMode::Px,
        (NodeKind::Group, _) => SizeMode::Auto,
        (NodeKind::Artboard { .. }, Dimension::FitContent) => SizeMode::FitContent,
        _ => SizeMode::Px,
    }
}

/// A basis's or a limit's mode, where every stored value is its own mode.
fn plain_mode(d: Dimension) -> SizeMode {
    match d {
        Dimension::Px(_) => SizeMode::Px,
        Dimension::Percent(_) => SizeMode::Percent,
        Dimension::Auto => SizeMode::Auto,
        Dimension::FitContent => SizeMode::FitContent,
    }
}

/// A stored size as an override mark's tooltip names it: the number
/// in its unit, or the keyword — *Reset to main · 50%*, *· fit content*.
pub(crate) fn dimension_words(d: &Dimension) -> String {
    match *d {
        Dimension::Px(v) => super::overrides::mark_num(v),
        Dimension::Percent(v) => format!("{}%", super::overrides::mark_num(v)),
        Dimension::Auto => SizeMode::Auto.word().to_owned(),
        Dimension::FitContent => SizeMode::FitContent.word().to_owned(),
    }
}

/// What a [`size_field`] did this frame.
pub(crate) struct SizeEdit {
    /// The number's own response, for the valve.
    pub resp: egui::Response,
    /// A mode picked from the unit's menu — committed directly, a conversion
    /// rather than an edit, as a unit flip is (`ui::value_field_suffixed`).
    pub picked: Option<SizeMode>,
    /// The number, from the frame it was typed or dragged away from what it showed
    /// through the frame the field lets go ([`edited`]) — so the valve's committing
    /// frame has it too.
    pub typed: Option<f64>,
    /// The override mark's ↺ was clicked.
    pub reset: bool,
    /// What the field's key was asked to do (Motion mode).
    pub key: ui::SlotAct,
}

/// A value field whose unit is a **menu of sizing modes**.
///
/// **The digits show a number where the number is a real size of the layer, the
/// keyword where the property is unset.**
///
/// - `number` given: the size in the unit the mode names — for a keyword, the size
///   it resolved to, the keyword standing where the unit would be. The Transform
///   card's W and H always pass one.
/// - `number` absent and the mode a keyword: the keyword in the digits' place,
///   `under` beneath it so a scrub starts from there, and **no unit at all** (the
///   Position card's unpinned inset, the Item card's basis and limits); typing or
///   dragging a number leaves it, landing in px with the menu back.
/// - `number` absent and no mode: the selection disagrees, and the digits read
///   "Mixed" ([`mixed_if`]).
///
/// Typing or dragging writes the number in px, or in % while the mode is %.
/// `mark` is an instance's override mark on the field, its ↺ answered as
/// [`SizeEdit::reset`]; `key` its key in Motion mode, answered as
/// [`SizeEdit::key`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn size_field(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    mode: Option<SizeMode>,
    number: Option<f64>,
    under: f64,
    modes: &[SizeMode],
    mark: Option<ui::FieldMark<'_>>,
    key: Option<ui::KeyMark<'_>>,
) -> SizeEdit {
    let mut v = number.unwrap_or(under);
    let start = v;
    let percent = mode == Some(SizeMode::Percent);
    // A ratio reads `16 : 9` and takes `4:3`, `2/1` or `1.5`.
    let ratio = mode == Some(SizeMode::Ratio) && number.is_some();
    // The keyword standing in the digits, when there is no number to show.
    let word = match (number, mode) {
        (None, Some(m @ (SizeMode::Auto | SizeMode::FitContent))) => Some(m.word()),
        _ => None,
    };
    let (resp, unit, act) = ui::value_field_unit_keyed(
        ui,
        size,
        prefix,
        // No unit under a keyword.
        word.is_none().then_some(Suffix {
            text: match (number, mode) {
                (Some(_), Some(m)) => m.word(),
                _ => "–",
            },
            clickable: modes.len() > 1,
            tooltip: "How this size is set",
        }),
        key,
        mark,
        &mut v,
        if ratio {
            Scrub::fine(0.01, 2).range(0.01..=100.0)
        } else if percent {
            Scrub::fine(0.25, 1)
        } else {
            Scrub::whole(0.5).range(0.0..=f64::MAX)
        },
        |d| match word {
            Some(w) => d.custom_formatter(move |_, _| w.into()),
            None if ratio => d
                .custom_formatter(|v, _| container::ratio_words(v))
                .custom_parser(container::parse_ratio),
            None => mixed_if(d.custom_formatter(ui::number(2)), number.is_none()),
        },
    );
    let picked = unit.and_then(|unit| {
        let rows: Vec<_> = modes.iter().map(|m| (m.label(), m.describe())).collect();
        let lit = modes.iter().position(|m| mode == Some(*m));
        ui::unit_menu(&unit, &rows, lit).map(|i| modes[i])
    });
    // Held until the valve's committing frame ([`edited`]).
    let typed = edited(&resp, v != start).then_some(v);
    SizeEdit {
        resp,
        picked,
        typed,
        reset: act.reset,
        key: act,
    }
}

impl MastikApp {
    /// The content box of container `id` along one axis — its drawn size less its
    /// padding — which is what a CSS percentage of it is a percentage of.
    pub(in crate::panels) fn content_extent(&self, id: NodeId, horizontal: bool) -> Option<f64> {
        let node = self.session.display_node(id)?;
        let size = match node.kind() {
            NodeKind::Artboard { size, .. } => *size,
            _ => self.session.preview_frame(id)?,
        };
        let pad = match node.display().map(|d| d.padding()) {
            Some(p) if horizontal => p[1] + p[3],
            Some(p) => p[0] + p[2],
            None => 0.0,
        };
        let extent = if horizontal { size.width } else { size.height } - pad;
        (extent > 0.0).then_some(extent)
    }

    /// One [`size_field`] row over a basis or a limit along an axis (`horizontal`),
    /// full width: typing writes px (or % while the mode is %), and a mode picked
    /// from the unit converts each subject's specified length in its own container
    /// ([`specified_along`]) — so switching the unit moves nothing.
    /// `drawn` is the first subject's drawn length, where a scrub under a keyword
    /// starts. `key`, a limit's binding: bound, the row is its chip. `along_main`
    /// converts each subject along its own flex container's main axis, for a basis.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn dimension_row(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        items: &[LayoutItem],
        label: &'static str,
        width: f32,
        get: impl Fn(&LayoutItem) -> Dimension,
        put: impl Fn(&mut LayoutItem, Dimension) + Copy,
        drawn: Option<f64>,
        horizontal: bool,
        along_main: bool,
        modes: &[SizeMode],
        key: Option<super::binding::FieldKey>,
    ) {
        let shown = shared(items, |i| get(i));
        let mode = shown.map(plain_mode);
        let number = match shown {
            Some(Dimension::Px(v) | Dimension::Percent(v)) => Some(v),
            _ => None,
        };
        // A limit's mark compares its binding with its literal, which is `Px(0)`
        // on every bound side, and its reset writes the main's binding with it.
        let slot = match key {
            Some(super::binding::FieldKey::Limit { slot, .. }) => Some(slot),
            _ => None,
        };
        let table = self.session.doc.variables();
        let mark = self.sub_mark(
            subjects,
            item_of,
            |n| Some(*n.item()),
            |i| (get(i), slot.and_then(|s| i.limit_vars[s])),
            |i, (d, v)| {
                put(i, d);
                if let Some(s) = slot {
                    i.limit_vars[s] = v;
                }
            },
            |id, item| Operation::SetLayoutItem { id, item },
            |(d, v)| match v.and_then(|v| table.get(v)) {
                Some(var) => var.name.clone(),
                None => dimension_words(d),
            },
        );
        if let Some(key) = key
            && self.bound_field_ui(ui, key, width, &mark)
        {
            return;
        }
        let edit = size_field(
            ui,
            egui::vec2(width, ui::CONTROL_H),
            Prefix::Label(label),
            mode,
            number,
            // Under a keyword, the size drawn, so a scrub starts from it.
            drawn.unwrap_or(0.0),
            modes,
            mark.as_ref().map(OverrideMark::field),
            None,
        );
        self.reset_marked(edit.reset, &mark);
        if let Some(key) = key {
            self.field_doors(ui, key, &edit.resp);
        }
        if let Some(m) = edit.picked {
            // Each subject's own value, converted in its own container from what it
            // **specifies** (`specified_along`): a mixed `100px`/`160px` basis picked
            // to px must not become 100 for both.
            let doc = &self.session.doc;
            let ops = subjects
                .iter()
                .filter_map(|id| {
                    let node = doc.get(*id)?;
                    let mut item = *node.item();
                    let was = get(&item);
                    // A basis runs along its own container's main axis, which a
                    // selection across containers does not share.
                    let horizontal = match along_main {
                        true => node
                            .parent()
                            .and_then(|p| doc.get(p))
                            .and_then(|p| match p.display() {
                                Some(Display::Flex(f)) => Some(f.direction.is_row()),
                                _ => None,
                            })
                            .unwrap_or(horizontal),
                        false => horizontal,
                    };
                    let extent = node
                        .parent()
                        .and_then(|p| self.content_extent(p, horizontal));
                    let drawn = self
                        .session
                        .preview_local_box(*id)
                        .map(|b| if horizontal { b.width() } else { b.height() });
                    let own = doc.resolved_kind(*id)?;
                    let length = specified_along(&own, was, horizontal, extent, drawn);
                    let to = match m {
                        SizeMode::Auto => Some(Dimension::Auto),
                        SizeMode::FitContent => Some(Dimension::FitContent),
                        SizeMode::Px => length.map(Dimension::Px),
                        SizeMode::Percent => length
                            .zip(extent)
                            .map(|(d, e)| Dimension::Percent((d / e * 1000.0).round() / 10.0)),
                        // Never offered here: a basis or a limit has no other side.
                        SizeMode::Ratio => None,
                    }?;
                    put(&mut item, to);
                    (item != *node.item()).then_some(Operation::SetLayoutItem { id: *id, item })
                })
                .collect();
            self.session.name_step(label, icon::ARROWS_OUT);
            self.commit_edit(Transaction(ops));
            return;
        }
        let tx = match edit.typed {
            Some(v) => {
                let to = if mode == Some(SizeMode::Percent) {
                    Dimension::Percent(v)
                } else {
                    Dimension::Px(v.max(0.0))
                };
                self.item_tx(subjects, |i| put(i, to))
            }
            None => Transaction(Vec::new()),
        };
        self.named_valve(label, icon::ARROWS_OUT, &edit.resp, tx);
    }

    /// The ops a mode picked from W's or H's unit menu writes for layer `id`. Each
    /// converts what the axis **specifies**, not the size drawn ([`specified_along`]):
    /// `px` writes it on the picked axis only (text goes through `baked_ops`' used
    /// kind, so a W gives an auto-width label `AutoHeight` and an H fixes the box),
    /// `%` converts against the container's content box, a keyword hands the size
    /// to the layout.
    pub(in crate::panels) fn size_mode_tx(
        &self,
        id: NodeId,
        horizontal: bool,
        mode: SizeMode,
        drawn: Size,
    ) -> Transaction {
        let doc = &self.session.doc;
        let Some(node) = doc.get(id) else {
            return Transaction(Vec::new());
        };
        let mut item = *node.item();
        let along = if horizontal {
            drawn.width
        } else {
            drawn.height
        };
        let mut ops = Vec::new();
        // What the axis specifies, converted: a grown or shrunk item's drawn size
        // includes the line's share, which writing it back would hand over twice.
        let extent = node
            .parent()
            .and_then(|p| self.content_extent(p, horizontal));
        let dim = if horizontal { item.width } else { item.height };
        let own = doc
            .resolved_kind(id)
            .map_or_else(|| node.kind().clone(), std::borrow::Cow::into_owned);
        let length = specified_along(&own, dim, horizontal, extent, Some(along)).unwrap_or(along);
        let to = match (mode, node.kind()) {
            // A group's px is its box; anything else's is its stored size, written
            // where it is drawn, with the keyword back to `auto`.
            (SizeMode::Px, NodeKind::Group) => Dimension::Px(length),
            // The picked axis only: the stored size takes `length` on it and keeps
            // its own on the other, so a stretched height does not outlive the stretch.
            (SizeMode::Px, k)
                if mastik_core::edit::resizable_size(k).is_some()
                    && !matches!(k, NodeKind::Text { .. }) =>
            {
                let stored = mastik_core::edit::resizable_size(k).unwrap_or_default();
                let size = if horizontal {
                    Size::new(length, stored.height)
                } else {
                    Size::new(stored.width, length)
                };
                if size != stored {
                    ops.push(Operation::SetGeometry {
                        id,
                        geometry: mastik_core::GeometryPatch::Size(size),
                    });
                }
                Dimension::Auto
            }
            (SizeMode::Px, _) => {
                if let Some(kind) = self.session.resolved.used_kind(doc, id) {
                    ops.extend(
                        baked_ops(id, node, node.transform(), kind)
                            .into_iter()
                            .filter(|op| matches!(op, Operation::SetGeometry { .. })),
                    );
                }
                Dimension::Auto
            }
            (SizeMode::Percent, _) => {
                let Some(extent) = extent else {
                    return Transaction(Vec::new());
                };
                Dimension::Percent((length / extent * 1000.0).round() / 10.0)
            }
            (SizeMode::Auto, _) => Dimension::Auto,
            (SizeMode::FitContent, _) => Dimension::FitContent,
            // From the drawn W : H; on W while H holds one, the ratio moves to W.
            // `build::keep_ratios` keeps the stored size to it.
            (SizeMode::Ratio, _) => {
                if drawn.width > 0.0 && drawn.height > 0.0 {
                    item.aspect_ratio = Some(container::AspectRatio {
                        ratio: drawn.width / drawn.height,
                        side: if horizontal {
                            container::RatioSide::Width
                        } else {
                            container::RatioSide::Height
                        },
                    });
                }
                Dimension::Auto
            }
        };
        // Any other mode on the side a ratio derives takes the side back from it.
        let side = if horizontal {
            container::RatioSide::Width
        } else {
            container::RatioSide::Height
        };
        if mode != SizeMode::Ratio && item.aspect_ratio.is_some_and(|r| r.side == side) {
            item.aspect_ratio = None;
        }
        if horizontal {
            item.width = to;
        } else {
            item.height = to;
        }
        if item != *node.item() {
            ops.push(Operation::SetLayoutItem { id, item });
        }
        Transaction(ops)
    }
}

/// The length a size or a basis **specifies** along one axis, for a unit switch
/// to convert: its own number — px as it is, a percentage of `extent` — and for
/// `auto` the stored size a shape or a frame has; `drawn` only where nothing is
/// specified, a keyword the layout resolves.
///
/// **Not the drawn size**: for a grown or shrunk item that includes the line's
/// share, which writing it back would hand over twice. `kind` is the node's at its
/// specified size, a bound width or height resolved (`Document::resolved_kind`);
/// the stored literal there is 0.
pub(super) fn specified_along(
    kind: &NodeKind,
    dim: Dimension,
    horizontal: bool,
    extent: Option<f64>,
    drawn: Option<f64>,
) -> Option<f64> {
    match dim {
        Dimension::Px(v) => Some(v),
        Dimension::Percent(p) => extent.map(|e| p * e / 100.0),
        // A text's `auto` is its content's, which only the layout knows.
        Dimension::Auto => match kind {
            NodeKind::Text { .. } => drawn,
            k => mastik_core::edit::resizable_size(k)
                .map(|s| if horizontal { s.width } else { s.height })
                .or(drawn),
        },
        Dimension::FitContent => drawn,
    }
}
