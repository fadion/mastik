//! The card's drawn rows: an instance's heading and drift summary, the reset row
//! and its ⋯ menu, a face's name line and count, the description and link, a
//! child's and a mixed selection's lines, and the leading glyphs they share.

use super::*;

pub(super) fn sum(a: Drift, b: Drift) -> Drift {
    Drift {
        fields: a.fields + b.fields,
        removed: a.removed + b.removed,
        order: a.order + b.order,
        local: a.local + b.local,
    }
}

/// *2 properties · 3 overrides · 1 local layer* — empty at zero, which is how it
/// disappears. A property's fields count once, as the property: properties are
/// the knobs meant to be turned, so they do not read as drift.
pub(super) fn drift_summary(d: Drift, p: PropDrift) -> String {
    let overrides = d.fields.saturating_sub(p.units) + d.removed + d.order;
    let mut parts = Vec::new();
    if p.props > 0 {
        parts.push(match p.props {
            1 => "1 property".to_string(),
            n => format!("{n} properties"),
        });
    }
    if overrides > 0 {
        parts.push(ui::count(overrides, "override"));
    }
    if d.local > 0 {
        parts.push(ui::count(d.local, "local layer"));
    }
    parts.join(" · ")
}

/// The face of an instance card — or a variant's, with `main` — the hexagon
/// (outline for an instance, filled for a `main`), an optional small caption over
/// the main's name as a link (or over a plain `title`), and the grey drift
/// summary on the right, after it the book that opens `docs` when there is one.
/// One line when `caption` is empty; several instances keep their count as the
/// caption, and a variant its set.
#[allow(clippy::too_many_arguments)]
pub(super) fn heading(
    ui: &mut egui::Ui,
    main: bool,
    caption: &str,
    link: Option<(NodeId, &str)>,
    title: Option<&str>,
    summary: &str,
    docs: &str,
    act: &mut Option<Act>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 9.0;
        let slot = glyph_slot(ui);
        let book_w = if docs.is_empty() { 0.0 } else { LINK_H + 9.0 };
        // **The name is cut to the room the row leaves it**: a plain label in a
        // horizontal row never wraps, and egui grows the parent to its widest row,
        // so a long name pushes every card below off the screen. The whole name in
        // the tooltip. (A variant's derived name is `name_and_count`'s.)
        let summary_w = if summary.is_empty() {
            0.0
        } else {
            let font = egui::FontId::proportional(ui::SMALL_PT);
            ui.painter()
                .layout_no_wrap(summary.to_owned(), font, theme::text::dim())
                .size()
                .x
                + 9.0
        };
        let arrow_w = ui
            .painter()
            .layout_no_wrap(
                icon::ARROW_UP_RIGHT.to_owned(),
                theme::icon_font(12.0),
                theme::text::dim(),
            )
            .size()
            .x
            + 4.0;
        let room = (ui.available_width() - summary_w - book_w).max(24.0);
        let block = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            if !caption.is_empty() {
                ui.label(
                    egui::RichText::new(caption)
                        .size(ui::SMALL_PT)
                        .color(theme::text::dim()),
                );
            }
            if let Some((main, name)) = link {
                // The name, then the ↗ — one target. **As tall as the name, not as
                // a control**: a horizontal row opens at `interact_size.y` and
                // would centre the name 4pt below a main's.
                ui.spacing_mut().interact_size.y = 0.0;
                let name_room = (room - arrow_w).max(12.0);
                let cut = ui
                    .painter()
                    .layout_no_wrap(
                        name.to_owned(),
                        egui::FontId::proportional(ui::HEAD_PT),
                        theme::text::strong(),
                    )
                    .size()
                    .x
                    > name_room;
                let resp = ui
                    .horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let name = ui
                            .scope(|ui| {
                                ui.set_max_width(name_room);
                                // Named in the row's own tooltip below, one
                                // tooltip rather than two stacked.
                                ui::label_act(
                                    ui,
                                    egui::RichText::new(name)
                                        .size(ui::HEAD_PT)
                                        .underline()
                                        .color(theme::text::strong()),
                                    ui::LabelCut::Quiet,
                                )
                            })
                            .inner;
                        let arrow = ui::label_act(
                            ui,
                            egui::RichText::new(icon::ARROW_UP_RIGHT)
                                .font(theme::icon_font(12.0))
                                .color(theme::text::dim()),
                            ui::LabelCut::Whole,
                        );
                        name | arrow
                    })
                    .inner
                    .on_hover_text(match cut {
                        true => format!("{name}\nGo to main component"),
                        false => "Go to main component".to_owned(),
                    });
                if resp.clicked() {
                    *act = Some(Act::GoToMain(main));
                }
            }
            if let Some(title) = title {
                ui.scope(|ui| {
                    ui.set_max_width(room);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(title)
                                .size(ui::HEAD_PT)
                                .color(theme::text::strong()),
                        )
                        .truncate(),
                    );
                });
            }
        });
        paint_hexagon(ui, main, slot, block.response.rect);
        if !summary.is_empty() || !docs.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // The open button at the line's end, its tooltip the link's host.
                if !docs.is_empty() {
                    let tip = if crate::private::on() {
                        "Open documentation".to_string()
                    } else {
                        format!("Open documentation: {}", mastik_core::node::link_host(docs))
                    };
                    if ui::icon_button(
                        ui,
                        icon::ARROW_SQUARE_OUT,
                        LINK_H,
                        ui::FIELD_BUTTON_GLYPH_PT,
                        false,
                        true,
                    )
                    .on_hover_text(tip)
                    .clicked()
                    {
                        open_doc_link(ui.ctx(), docs);
                    }
                }
                if !summary.is_empty() {
                    ui.label(
                        egui::RichText::new(summary)
                            .size(ui::SMALL_PT)
                            .color(theme::text::dim()),
                    );
                }
            });
        }
    });
}

/// The push rows one instance's ⋯ menu carries (`push::push_rows`): what each
/// would write, why none can, and the hovered row's tooltip.
pub(super) struct PushMenu<'a> {
    pub(super) p: mastik_core::push::Pushable,
    pub(super) refusal: Option<String>,
    pub(super) tip: &'a mut dyn FnMut(mastik_core::push::Kind) -> String,
}

/// **Reset all**, **Detach**, and — where there is one main to count against —
/// the overflow of counted resets, then, for one instance, the pushes.
#[allow(clippy::too_many_arguments)]
pub(super) fn reset_row(
    ui: &mut egui::Ui,
    d: Drift,
    p: PropDrift,
    overflow: bool,
    kit: Option<&crate::kits::card::KitLine>,
    mut push: Option<PushMenu<'_>>,
    act: &mut Option<Act>,
) {
    // A kit instance always has the ⋯, for its kit rows.
    let overflow = overflow || kit.is_some();
    let gap = ui::CARD_COL_GAP;
    let h = ui::CONTROL_H;
    let w = ui.available_width();
    let dots = if overflow { h + gap } else { 0.0 };
    let half = ((w - dots - gap) / 2.0).max(0.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let any = d.any();
        let state = if any {
            FieldButton::Off
        } else {
            FieldButton::Disabled
        };
        let reset = ui::action_button(
            ui,
            icon::ARROW_COUNTER_CLOCKWISE,
            "Reset all",
            state,
            egui::vec2(half, h),
        )
        .on_hover_text(if any {
            "Put everything back as the main has it — your own layers stay"
        } else {
            "Nothing here differs from the main component"
        });
        if any && reset.clicked() {
            *act = Some(Act::Reset(Kind::All));
        }
        if ui::action_button(
            ui,
            icon::LINK_BREAK,
            "Detach",
            FieldButton::Off,
            egui::vec2(half, h),
        )
        .on_hover_text(crate::input::tip(
            "Detach instance",
            crate::input::Action::DetachInstance,
        ))
        .clicked()
        {
            *act = Some(Act::Detach);
        }
        if overflow {
            let more =
                ui::field_button(ui, icon::DOTS_THREE, h, FieldButton::Off).on_hover_text("More");
            egui::Popup::menu(&more)
                .align(egui::RectAlign::BOTTOM_END)
                .gap(ui::MENU_GAP)
                .show(|ui| {
                    ui::popup_rows(ui);
                    // **As wide as its longest row, not as the screen**: `menu_row`
                    // takes the available width, which in a popup's `Area` is the
                    // whole screen.
                    let ctx = ui.ctx().clone();
                    let label_w = |t: &str| {
                        ctx.fonts_mut(|f| {
                            f.layout_no_wrap(
                                t.to_string(),
                                egui::FontId::proportional(ui::SMALL_PT),
                                egui::Color32::WHITE,
                            )
                            .size()
                            .x
                        })
                    };
                    // The labels once, measured here and drawn below, so a row
                    // renamed longer cannot outgrow the width set for it.
                    const PROPS: &str = "Reset properties";
                    let rows = [
                        (
                            Kind::Fields,
                            "Reset fields",
                            d.fields.saturating_sub(p.units),
                        ),
                        (Kind::Children, "Restore removed children", d.removed),
                        (Kind::Order, "Reset order", d.order),
                    ];
                    // The kit rows count too, with their glyph's room.
                    let kit_labels: Vec<String> = kit
                        .map(|k| {
                            vec![
                                format!("Go to main in {}", k.kit_name),
                                "Accept kit updates".into(),
                                "Make local…".into(),
                            ]
                        })
                        .unwrap_or_default();
                    const GLYPH_ROOM: f32 = 22.0;
                    let pushes: &[&str] = match push {
                        Some(_) => &super::push::PUSH_LABELS,
                        None => &[],
                    };
                    let widest = std::iter::once(PROPS)
                        .chain(rows.iter().map(|(_, l, _)| *l))
                        .chain(pushes.iter().copied())
                        .map(label_w)
                        .chain(kit_labels.iter().map(|l| label_w(l) + GLYPH_ROOM))
                        .fold(0.0, f32::max);
                    ui.set_width((8.0 + widest + 24.0 + 16.0 + 8.0).ceil());
                    // A count only where there is something to reset; the dimmed
                    // row already says there is nothing.
                    let count_of = |n: usize| (n > 0).then(|| n.to_string());
                    // Properties and fields count, and reset, separately. Present
                    // wherever the component has properties, and disabled at zero
                    // like its neighbours.
                    if p.defined {
                        let count = count_of(p.props);
                        let row = ui::MenuRow::new("", PROPS)
                            .accel(count.as_deref())
                            .enabled(p.props > 0);
                        if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() && p.props > 0 {
                            *act = Some(Act::ResetProperties);
                        }
                    }
                    for (kind, label, n) in rows {
                        let count = count_of(n);
                        let row = ui::MenuRow::new("", label)
                            .accel(count.as_deref())
                            .enabled(n > 0);
                        if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() && n > 0 {
                            *act = Some(Act::Reset(kind));
                        }
                    }
                    // The pushes, the resets' opposite, under their own rules.
                    if let Some(m) = push.as_mut()
                        && let Some(kind) = super::push::push_rows(
                            ui,
                            m.p,
                            p.defined,
                            m.refusal.as_deref(),
                            &mut *m.tip,
                        )
                    {
                        *act = Some(Act::Push(kind));
                    }
                    // The kit rows, after the resets: where the main lives, the
                    // update when one waits, and the way out.
                    if let Some(k) = kit {
                        ui::menu_sep(ui);
                        let go = format!("Go to main in {}", k.kit_name);
                        if ui::menu_item(ui, icon::ARROW_UP_RIGHT, &go, ui::MENU_ROW_H).clicked() {
                            *act = Some(Act::GoToKitMain);
                        }
                        if k.waiting.is_some()
                            && ui::menu_item(
                                ui,
                                icon::ARROW_CIRCLE_DOWN,
                                "Accept kit updates",
                                ui::MENU_ROW_H,
                            )
                            .clicked()
                        {
                            *act = Some(Act::AcceptKitUpdate(k.kit.clone()));
                        }
                        ui::menu_sep(ui);
                        if ui::menu_item(ui, icon::LINK_BREAK, "Make local…", ui::MENU_ROW_H)
                            .clicked()
                        {
                            *act = Some(Act::MakeLocal(k.top));
                        }
                    }
                });
        }
    });
}

/// A card's one-line face: the glyph in its slot (`None` for the filled hexagon),
/// the name beside it, and — with `instances` — the count after the name
/// ([`count_link`]). A main's face and a set's on the Variants card share this
/// layout. The name is cut first, whole in a tooltip, so the count always shows.
/// Answers whether the count was clicked.
pub(crate) fn name_line(
    ui: &mut egui::Ui,
    glyph: Option<&str>,
    name: &str,
    instances: Option<usize>,
) -> bool {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 9.0;
        let slot = glyph_slot(ui);
        // In a block, as the name alone was: a row's child placed straight into
        // this horizontal is centred in its interact height, 12pt lower.
        let block = ui.vertical(|ui| name_and_count(ui, name, instances)).inner;
        match glyph {
            None => paint_hexagon(ui, true, slot, block.rect),
            Some(g) => paint_glyph(ui, g, slot, block.rect),
        }
        block.clicked
    })
    .inner
}

/// What [`name_and_count`] drew: the name's rect, which a leading glyph centres
/// on, and whether the count was clicked.
pub(super) struct NameCount {
    rect: egui::Rect,
    pub(super) clicked: bool,
}

/// A face's name at 13pt and, with `instances`, its count after it at the same
/// size ([`count_link`]) — the name cut to leave the count its room. A variant's
/// derived name on its face draws this bare.
pub(super) fn name_and_count(ui: &mut egui::Ui, name: &str, instances: Option<usize>) -> NameCount {
    // **No interact height**, as `heading`'s name: a horizontal row opens
    // `interact_size.y` tall and centres in it. Scoped, or every row under a
    // variant's name would lose it too.
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 0.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COUNT_GAP;
            let count_w = instances.map_or(0.0, |n| {
                ui.painter()
                    .layout_no_wrap(
                        ui::count(n, "instance"),
                        egui::FontId::proportional(NAME_PT),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x
                    + COUNT_GAP
            });
            let room = (ui.available_width() - count_w).max(24.0);
            let rect = ui
                .scope(|ui| {
                    ui.set_max_width(room);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(name)
                                .size(NAME_PT)
                                .color(theme::text::strong()),
                        )
                        .truncate(),
                    )
                    .rect
                })
                .inner;
            let clicked = instances.is_some_and(|n| count_link(ui, n));
            NameCount { rect, clicked }
        })
        .inner
    })
    .inner
}

/// A face's name size, and the count's after it.
const NAME_PT: f32 = ui::HEAD_PT;
/// A description note's text size, and the air above it on a card.
const DESC_PT: f32 = ui::SMALL_PT;
pub(super) const DESC_GAP: f32 = 2.0;
/// The side of the buttons on a heading and in the link field.
const LINK_H: f32 = ui::FIELD_BUTTON;

/// The documentation link a main shows: its own, else its set's; empty when
/// neither has one.
pub(crate) fn doc_link_of(doc: &mastik_core::Document, main: NodeId) -> &str {
    let own = doc.get(main).map(|n| n.doc_link()).unwrap_or_default();
    if !own.is_empty() {
        return own;
    }
    mastik_core::variant::set_of(doc, main)
        .and_then(|s| doc.get(s))
        .map(|s| s.doc_link())
        .unwrap_or_default()
}

/// Hand a stored link to the system browser. Checked again here so that only an
/// `http`/`https` address ever leaves the app, whatever a file carried.
pub(crate) fn open_doc_link(ctx: &egui::Context, url: &str) {
    if mastik_core::node::web_link(url).is_ok_and(|u| u == url) && !url.is_empty() {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }
}

/// An instance's main's description, read-only and dim under its face: the
/// variant's own, else its set's. Nothing when neither has one, or in private
/// mode, which masks descriptions as it does names.
pub(super) fn description_note(doc: &mastik_core::Document, main: NodeId, ui: &mut egui::Ui) {
    if crate::private::on() {
        return;
    }
    let own = doc.get(main).map(|n| n.description()).unwrap_or_default();
    let text = if own.is_empty() {
        mastik_core::variant::set_of(doc, main)
            .and_then(|s| doc.get(s))
            .map(|s| s.description())
            .unwrap_or_default()
    } else {
        own
    };
    if text.is_empty() {
        return;
    }
    ui.add_space(DESC_GAP);
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(DESC_PT)
                .color(theme::text::dim()),
        )
        .wrap(),
    );
}
/// The air between a face's name and its count.
const COUNT_GAP: f32 = 6.0;

/// *4 instances* after a face's name: [`ui::word_link_underlined`] at the name's
/// size, and a click selects them all. At zero there is nothing to select:
/// plain and dim, no underline and no tooltip. Answers whether it was clicked.
fn count_link(ui: &mut egui::Ui, instances: usize) -> bool {
    let text = ui::count(instances, "instance");
    if instances == 0 {
        ui.label(
            egui::RichText::new(text)
                .size(NAME_PT)
                .color(theme::text::dim()),
        );
        return false;
    }
    ui::word_link_underlined(ui, &text, NAME_PT)
        .on_hover_text("Select all instances")
        .clicked()
}

/// *Duplicate*, which a variant's face shares. Shortened from *Duplicate as
/// component* on the card that already says what it is; the context menu keeps
/// the long name, where nothing around it does.
pub(super) fn main_tail(ui: &mut egui::Ui, act: &mut Option<Act>) {
    let h = ui::CONTROL_H;
    let w = ui.available_width();
    if ui::action_button(
        ui,
        icon::COPY_SIMPLE,
        "Duplicate",
        FieldButton::Off,
        egui::vec2(w, h),
    )
    .on_hover_text("A copy that is a new main, not an instance of this one")
    .clicked()
    {
        *act = Some(Act::DuplicateAsComponent);
    }
}

/// *In Button instance · Go to main*, or *Local to this instance · no
/// counterpart* — a row of the identity card. A local layer leads with
/// [`icon::INSTANCE_LOCAL`], the instance's hexagon with a plus beside it, not a
/// bare `+`, which at the head of a row reads as a button.
pub(super) fn child_line(ui: &mut egui::Ui, main_name: &str, linked: bool, act: &mut Option<Act>) {
    let (glyph, text) = if linked {
        (icon::HEXAGON, format!("In {main_name} instance"))
    } else {
        (icon::INSTANCE_LOCAL, "Local to this instance".to_string())
    };
    let mut slot = egui::Rect::NOTHING;
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 9.0;
        slot = glyph_slot(ui);
        // **Cut to what *Go to main* leaves**, or a long main name pushes the
        // button and every card below off the screen.
        let button = if linked {
            ui::action_button_w(ui.ctx(), "Go to main") + ui.spacing().item_spacing.x
        } else {
            0.0
        };
        let room = (ui.available_width() - button).max(24.0);
        ui.scope(|ui| {
            ui.set_max_width(room);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .size(ui::CONTROL_PT)
                        .color(theme::text::strong()),
                )
                .truncate(),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if linked {
                let label = "Go to main";
                let w = ui::action_button_w(ui.ctx(), label);
                if ui::action_button(
                    ui,
                    icon::ARROW_UP_RIGHT,
                    label,
                    FieldButton::Off,
                    egui::vec2(w, ui::CONTROL_H),
                )
                .on_hover_text("Go to main component")
                .clicked()
                {
                    *act = Some(Act::GoToSource);
                }
            } else {
                ui.label(
                    egui::RichText::new("no counterpart")
                        .size(ui::SMALL_PT)
                        .color(theme::text::dim()),
                );
            }
        });
    });
    // The hexagon a point above the row's centre, or it sits low against the words.
    let lift = if linked { 1.0 } else { 0.0 };
    paint_glyph(
        ui,
        glyph,
        slot,
        row.response.rect.translate(egui::vec2(0.0, -lift)),
    );
}

impl MastikApp {
    /// The button under a local layer's *no counterpart* line: *Push to ‹main›*,
    /// the whole row wide, disabled with the reason where the layer cannot go.
    pub(super) fn push_layer_button(
        &mut self,
        ui: &mut egui::Ui,
        layer: NodeId,
        act: &mut Option<Act>,
    ) {
        let doc = &self.session.doc;
        let Some(root) = doc
            .get(layer)
            .and_then(|n| n.parent())
            .and_then(|p| component::instance_root(doc, p))
        else {
            return;
        };
        let label = format!("Push to {}", self.push_main_name(root));
        let refusal = self.layer_push_refusal(layer);
        let state = match refusal {
            Some(_) => FieldButton::Disabled,
            None => FieldButton::Off,
        };
        let size = egui::vec2(ui.available_width(), ui::CONTROL_H);
        let resp = ui::action_button(ui, icon::PUSH_TO_MAIN, &label, state, size);
        let resp = match &refusal {
            Some(why) => resp.on_hover_text(why),
            None => resp.on_hover_text(
                "Put this layer into the main, at the same place — every instance gets it",
            ),
        };
        if refusal.is_none() && resp.clicked() {
            *act = Some(Act::PushLayer(layer));
        }
    }
}

/// *2 instances · 3 other layers*, and *Select instances* to narrow to them.
pub(super) fn mixed_line(
    ui: &mut egui::Ui,
    roots: &[NodeId],
    others: usize,
    act: &mut Option<Act>,
) {
    let mut slot = egui::Rect::NOTHING;
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 9.0;
        slot = glyph_slot(ui);
        ui.label(
            egui::RichText::new(format!(
                "{} · {}",
                ui::count(roots.len(), "instance"),
                ui::count(others, "other layer")
            ))
            .size(ui::CONTROL_PT)
            .color(theme::text::strong()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = "Select instances";
            let w = ui::action_button_w(ui.ctx(), label);
            if ui::action_button(
                ui,
                icon::SELECTION_ALL,
                label,
                FieldButton::Off,
                egui::vec2(w, ui::CONTROL_H),
            )
            .clicked()
            {
                *act = Some(Act::Select(roots.to_vec()));
            }
        });
    });
    paint_glyph(ui, icon::HEXAGON, slot, row.response.rect);
}

/// The leading glyph's column, reserved before the row's other content exists.
/// ⚠️ **Painted afterwards ([`paint_glyph`]) rather than laid out as a label**: a
/// horizontal row centres each item against the height the row has *so far*, so a
/// glyph placed first would sit top-aligned beside a two-line block.
fn glyph_slot(ui: &mut egui::Ui) -> egui::Rect {
    ui.allocate_exact_size(egui::vec2(16.0, 0.0), egui::Sense::hover())
        .0
}

/// The leading glyph, centred on `beside` — the block or the row it leads.
fn paint_glyph(ui: &egui::Ui, glyph: &str, slot: egui::Rect, beside: egui::Rect) {
    ui.painter().text(
        egui::pos2(slot.center().x, beside.center().y),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(16.0),
        theme::text::strong(),
    );
}

/// The hexagon in a face's glyph slot: **filled** for a main or a variant
/// (`ui::paint_hexagon_filled`), outline for an instance.
fn paint_hexagon(ui: &egui::Ui, filled: bool, slot: egui::Rect, beside: egui::Rect) {
    if filled {
        crate::ui::paint_hexagon_filled(
            ui.painter(),
            egui::pos2(slot.center().x, beside.center().y),
            16.0,
            theme::text::strong(),
        );
    } else {
        paint_glyph(ui, icon::HEXAGON, slot, beside);
    }
}
