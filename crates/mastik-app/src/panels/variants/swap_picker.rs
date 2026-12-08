//! The swap picker: its dropdown and search, the list of mains it offers (the
//! document's own, its vault's and the library kits' unused ones) grouped under
//! their headings, and the swap to a kit main the document has never used.

use super::*;

/// The height of a swap list's rows, which scroll past it.
const SWAP_LIST_H: f32 = 240.0;

/// The **swap picker** (§15 D983): a dropdown of the mains `options` answers for
/// the search typed at its top, showing `shown`, answering the main picked and
/// whether the dropdown is open — the caller asks for the library's kits while it
/// is, so a kit's mains not yet used here can be listed (§15 D1019). The search
/// lives in egui's memory under the dropdown's id while it is open and is cleared
/// when it closes, so every opening starts from the whole filtered list. A row
/// hovers its main's description, read in `doc` or the kit's published state.
#[allow(clippy::too_many_arguments)]
pub(super) fn swap_picker(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug + Copy,
    width: f32,
    shown: &str,
    current: Option<NodeId>,
    doc: &mastik_core::Document,
    options: impl Fn(&str) -> Vec<SwapOption>,
    enabled: Option<&str>,
) -> (Option<SwapTarget>, bool) {
    let mut pick = None;
    let mut open = false;
    let search_id = egui::Id::unique(("swap-search", salt));
    ui::disable_unless(ui, enabled.is_none(), |ui| {
        ui::combo_height(ui);
        let resp = egui::ComboBox::from_id_salt(salt)
            .icon(ui::combo_chevron)
            .width(width)
            // A long main's name is cut, or the combo grows past `width` and the
            // card with it.
            .truncate()
            // A popup you click into, the font family's case (`typography.rs`):
            // `CloseOnClick` would dismiss it on the click into the search field,
            // so a pick closes it by hand below.
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            // Room for the search field, a note and the whole list, so only the
            // list scrolls.
            .height(SWAP_LIST_H + 80.0)
            .selected_text(ui::combo_text(shown))
            .show_ui(ui, |ui| {
                ui::menu_rows(ui);
                ui.spacing_mut().item_spacing.y = 3.0;
                let mut search = ui
                    .data(|d| d.get_temp::<String>(search_id))
                    .unwrap_or_default();
                // The family list's search field.
                let private = crate::private::on();
                ui::disable_unless(ui, !private, |ui| {
                    ui::search_box(
                        ui,
                        egui::vec2(width.max(160.0), ui::CONTROL_H),
                        &mut search,
                        if private {
                            crate::private::DECLINE_SEARCH
                        } else {
                            "Search…"
                        },
                        search_id.with("field"),
                    );
                });
                ui.data_mut(|d| d.insert_temp(search_id, search.clone()));
                // Private mode lists every row: a search over hidden names would
                // say what they hold.
                let found = options(if private { "" } else { &search });
                if found.is_empty() {
                    ui::empty_note(ui, "No mains match");
                }
                // 🚨 **One height, whatever the list holds.** A popup is measured
                // once, on its first frame, and can shrink but never grow back: a
                // list that opened short (a kit still loading, a search matching
                // little) would keep one row's room as rows arrive.
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .max_height(SWAP_LIST_H)
                    .min_scrolled_height(SWAP_LIST_H)
                    .show(ui, |ui| {
                        for (heading, group) in swap_groups(found) {
                            if let Some(h) = &heading {
                                // A kit's heading wears the kit glyph, *Preferred*
                                // a star; *This document*, which is no kit, none.
                                let glyph = match h.kit.as_str() {
                                    "" => None,
                                    PREFERRED => Some(icon::STAR),
                                    _ => Some(icon::PACKAGE),
                                };
                                swap_heading(ui, glyph, &h.name, &h.status);
                            }
                            for (target, name, _) in group {
                                let on =
                                    matches!(target, SwapTarget::Here(id) if current == Some(id));
                                let mut row = ui.selectable_label(on, name.as_str());
                                let about = target.description(doc);
                                if !about.is_empty() && !crate::private::on() {
                                    row = row.on_hover_text(about);
                                }
                                if row.clicked() {
                                    pick = Some(target);
                                    ui.close();
                                }
                            }
                        }
                    });
            });
        open = resp.inner.is_some();
        if !open {
            ui.data_mut(|d| d.remove::<String>(search_id));
        }
        if let Some(why) = enabled {
            resp.response.on_disabled_hover_text(why);
        }
    });
    (pick, open)
}

/// What a swap picker's row swaps to.
#[derive(Clone)]
pub(crate) enum SwapTarget {
    /// A main the document holds — its own, or a kit's vendored copy.
    Here(NodeId),
    /// A main of `kit`'s published state the document has never used, by its id
    /// in that state: vendored at the swap, in the swap's own transaction (§15
    /// D1019).
    Kit {
        kit: crate::kits::index::KitEntry,
        published: std::sync::Arc<mastik_core::kit::Published>,
        main: NodeId,
    },
}

impl SwapTarget {
    /// The main's description, read in `doc` or the kit's published state;
    /// empty when it has none.
    fn description(&self, doc: &mastik_core::Document) -> String {
        let (d, id) = match self {
            SwapTarget::Here(m) => (doc, *m),
            SwapTarget::Kit {
                published, main, ..
            } => (published.document(), *main),
        };
        d.get(id)
            .map(|n| n.description().to_string())
            .unwrap_or_default()
    }
}

/// A main the swap picker offers: what it swaps to, its name, and the kit it
/// comes from as a heading — or `None` for one of the document's own (§5.3e).
pub(super) type SwapOption = (SwapTarget, String, Option<KitHeading>);

/// The heading key of a swap property's preferred mains, which no kit id can be.
pub(super) const PREFERRED: &str = "\u{1}preferred";

/// A swap picked from a kit main not yet vendored, kept until the card is drawn:
/// building it takes the id source, which the card's borrow of the document
/// holds (§15 D1019).
pub(super) struct KitSwap {
    pub(super) kit: crate::kits::index::KitEntry,
    pub(super) published: std::sync::Arc<mastik_core::kit::Published>,
    pub(super) main: NodeId,
    pub(super) roots: Vec<NodeId>,
    /// The swap property the pick was made in, or `None` for the nested copy's
    /// own *Swap* row.
    pub(super) prop: Option<Keyed<Property>>,
}

/// A library kit and its published state as the shelf holds it, current.
pub(super) type Shelved = (
    crate::kits::index::KitEntry,
    std::sync::Arc<mastik_core::kit::Published>,
);

/// Every swap row's list at `copy` (§15 D1019): the mains `swap::options` gives
/// — the document's own and its vault's — and each shelved kit's that the
/// document does not hold yet (`kit::swap_offers`), sorted by name.
///
/// **One heading per kit, whatever its rows**: `kit_heading` reads a vault copy's
/// own version and an unused main would read the library's, so while an update
/// waits a group shared by both would read one or the other by which name sorted
/// first. A kit the document holds
/// anything of reads the **oldest version held** — the version the update pill
/// counts from (`Waiting::held`) — on every row; one it holds nothing of reads
/// the library's, the version a pick would vendor.
pub(super) fn swap_list(
    doc: &mastik_core::Document,
    kits: &[crate::kits::index::KitEntry],
    shelves: &[Shelved],
    copy: NodeId,
    filter: &str,
    preferred: &[NodeId],
    search: &str,
) -> Vec<SwapOption> {
    let name_of = |d: &mastik_core::Document, id: NodeId| crate::private::layer(d, id).into_owned();
    // A swap property's preferred mains lead, in their own order and once.
    let first = swap::preferred(doc, copy, preferred, search);
    let lead: Vec<SwapOption> = first
        .iter()
        .map(|&m| {
            let heading = KitHeading {
                kit: PREFERRED.into(),
                name: "Preferred".into(),
                status: String::new(),
            };
            (SwapTarget::Here(m), name_of(doc, m), Some(heading))
        })
        .collect();
    let mut out: Vec<SwapOption> = swap::options(doc, copy, filter, search)
        .into_iter()
        .filter(|m| !first.contains(m))
        .map(|m| {
            let h = crate::kits::index::kit_heading(doc, kits, m);
            (SwapTarget::Here(m), name_of(doc, m), h)
        })
        .collect();
    for (k, p) in shelves {
        for m in mastik_core::kit::swap_offers(doc, &k.id, p, copy, filter, search) {
            let heading = KitHeading {
                kit: k.id.clone(),
                name: k.name.clone(),
                status: String::new(),
            };
            let target = SwapTarget::Kit {
                kit: k.clone(),
                published: p.clone(),
                main: m,
            };
            out.push((target, name_of(p.document(), m), Some(heading)));
        }
    }
    // The oldest version held of each kit, read off the vault's tops.
    let mut held: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    if let Some(v) = doc.vault().and_then(|v| doc.get(v)) {
        for o in v
            .children()
            .iter()
            .filter_map(|t| doc.get(*t).and_then(|n| n.origin()))
        {
            let e = held.entry(o.kit.as_str()).or_insert(o.version);
            *e = (*e).min(o.version);
        }
    }
    for (_, _, h) in &mut out {
        let Some(h) = h else { continue };
        let Some(k) = kits.iter().find(|k| k.id == h.kit) else {
            continue; // *unavailable*, `kit_heading`'s own word.
        };
        h.status = format!(
            "v{}",
            held.get(h.kit.as_str()).copied().unwrap_or(k.version)
        );
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    lead.into_iter().chain(out).collect()
}

/// The swap picker's list grouped as 4F has it (§15 D1014): the document's own
/// mains first, under *This document* only when a kit group follows, then one
/// group per kit by name, each in the name order `swap::options` gave. A swap
/// property's *Preferred* mains lead them all, under their own heading.
///
/// **Grouped by the kit's id, not its heading's name**: two kits may share a
/// name, and two the library has lost may both read *Kit*.
pub(super) fn swap_groups(found: Vec<SwapOption>) -> Vec<(Option<KitHeading>, Vec<SwapOption>)> {
    let mut preferred: Option<(KitHeading, Vec<SwapOption>)> = None;
    let mut own = Vec::new();
    let mut kits: Vec<(KitHeading, Vec<SwapOption>)> = Vec::new();
    for o in found {
        match o.2.clone() {
            None => own.push(o),
            Some(h) if h.kit == PREFERRED => preferred.get_or_insert((h, Vec::new())).1.push(o),
            Some(h) => match kits.iter_mut().find(|(k, _)| k.kit == h.kit) {
                Some((_, g)) => g.push(o),
                None => kits.push((h, vec![o])),
            },
        }
    }
    kits.sort_by_key(|(h, _)| (h.name.to_lowercase(), h.kit.clone()));
    // *Preferred* leads, in the property's order.
    let named = preferred.is_some() || !kits.is_empty();
    let mut out: Vec<(Option<KitHeading>, Vec<SwapOption>)> =
        preferred.into_iter().map(|(h, g)| (Some(h), g)).collect();
    if !own.is_empty() {
        let heading = named.then(|| KitHeading {
            kit: String::new(),
            name: "This document".into(),
            status: String::new(),
        });
        out.push((heading, own));
    }
    out.extend(kits.into_iter().map(|(h, g)| (Some(h), g)));
    out
}

/// A group's heading in the swap picker: the kit glyph, the name, and its status
/// on the right.
fn swap_heading(ui: &mut egui::Ui, glyph: Option<&str>, name: &str, status: &str) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::hover());
    let p = ui.painter();
    let y = rect.center().y;
    let mut x = rect.left() + 4.0;
    if let Some(g) = glyph {
        p.text(
            egui::pos2(x, y),
            egui::Align2::LEFT_CENTER,
            g,
            theme::icon_font(12.0),
            theme::text::dim(),
        );
        x += 16.0;
    }
    p.text(
        egui::pos2(x, y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(ui::SMALL_PT),
        theme::text::muted(),
    );
    p.text(
        egui::pos2(rect.right() - 4.0, y),
        egui::Align2::RIGHT_CENTER,
        status,
        egui::FontId::proportional(ui::CAPTION_PT),
        theme::text::faint(),
    );
}

impl MastikApp {
    /// Swap `s.roots` to a kit main this document has never used (§15 D1019):
    /// vendor it, then the swap the row would have made — the nested copy's own,
    /// carrying its variant values (4Q), or the property's — against the document
    /// the vendoring leaves, all one transaction and one undo step.
    pub(super) fn swap_to_kit(&mut self, s: KitSwap) {
        let built = mastik_core::kit::vendored(
            &self.session.doc,
            &mut self.session.ids,
            &s.kit.id,
            s.kit.version,
            &s.published,
            s.main,
        );
        let (mut ops, scratch, shown) = match built {
            Ok(b) => b,
            // A main, or a kit's modes, held at an older version — a held kit
            // lacking a mode the publish read (§15 D1064).
            Err(
                mastik_core::kit::KitError::NeedsUpdate(_) | mastik_core::kit::KitError::Modes(_),
            ) => {
                self.session.fail(
                    "This kit has an update to accept before that component can be swapped in"
                        .to_string(),
                );
                return;
            }
            // §15 D1036 (2): a kit built on this one.
            Err(mastik_core::kit::KitError::Circular(own)) => {
                let own = match self.session.doc.get(own) {
                    Some(_) => crate::private::layer(&self.session.doc, own),
                    None => "component".into(),
                };
                self.session.fail(format!(
                    "That component uses this kit's {own}, so it cannot be swapped in here"
                ));
                return;
            }
            Err(e) => {
                self.session
                    .fail(format!("That component could not be swapped in ({e:?})"));
                return;
            }
        };
        let swap: Vec<mastik_core::Operation> = match &s.prop {
            None => s
                .roots
                .iter()
                .filter_map(|r| variant::swap_carrying(&scratch, *r, shown))
                .flat_map(|tx| tx.0)
                .collect(),
            Some(p) => variant::set_property(&scratch, &s.roots, p, &PropValue::Swap(shown)),
        };
        if swap.is_empty() {
            self.session
                .fail("That component cannot be swapped in here".to_string());
            return;
        }
        ops.extend(swap);
        self.session.name_step("Swap", icon::SWAP);
        if self.commit_edit(Transaction(ops))
            && let Some(doc) = self.session.doc.meta().id.clone()
        {
            // A kit used now, first in the insert picker's order.
            let order = self.library.local.kit_use.entry(doc).or_default();
            order.retain(|k| *k != s.kit.id);
            order.insert(0, s.kit.id.clone());
            self.library.local.save();
        }
    }
}
