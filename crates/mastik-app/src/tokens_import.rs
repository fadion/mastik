//! Design tokens import (`docs/design/styles-variables.md`, *Design tokens*): a
//! DTCG `tokens.json` read back into the document's variables and styles, once or
//! linked.
//!
//! The reading and the comparison are `mastik_export::dtcg_in`'s; this module
//! opens the file, draws the review — one row per change, a box each — and
//! commits the ticked rows as one undo step, *Import tokens*. A linked file is
//! watched as a kit's file is, and its pill opens the review of only what the
//! file changed since it was last applied.

use crate::app::MastikApp;
use crate::data::link::{MAX_READ, Stat, on_disk, read_linked, tokens_text, where_label};
use crate::theme::{self, color, icon};
use crate::ui::{self, FieldButton};
use eframe::egui;
use mastik_core::meta::TokensLink;
use mastik_core::{IdSource, Transaction};
use mastik_export::dtcg_in::{self, Change, Review, Row, Shown};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The box's width: a value column per mode needs more than batch rename's.
const W: f32 = 620.0;
/// The card's inset, every canvas card's.
const PAD: f32 = crate::ui::CANVAS_CARD_PAD;
/// The list scrolls past this height.
const LIST_H: f32 = 380.0;
const ROW_H: f32 = 26.0;
const ROW_H2: f32 = 38.0;
const GROUP_H: f32 = 24.0;
/// The box and tag columns.
const BOX_W: f32 = 22.0;
const GAP: f32 = 8.0;
/// A row's own inset inside the list's [`GAP`] margin, so its box and the *Token*
/// column line up with the card's [`PAD`], as the chips and the footer's box do.
const ROW_IN: f32 = PAD - GAP;
/// The widest a mode's value column grows.
const COL_W: f32 = 150.0;

/// How often a linked file is looked at while its document is open — the kits'
/// interval, and on the frame the window regains the focus.
const WATCH_EVERY: f64 = crate::kits::updates::WATCH_EVERY;

/// The review box, while it is open.
pub(crate) struct TokensImport {
    path: PathBuf,
    /// The file as read, kept to record it as applied when linked.
    text: String,
    /// The collection the file's tokens that name none land in, recorded with
    /// the link.
    into: mastik_core::variable::CollectionId,
    review: Review,
    ticked: Vec<bool>,
    filter: Option<Change>,
    /// The groups closed by their caret.
    collapsed: HashSet<String>,
    /// *Keep this file linked*.
    link: bool,
    /// Whether the file has a path to link: a browser drag brings only bytes.
    linkable: bool,
    /// Opened by the linked file's pill: its Cancel is *Later*.
    from_link: bool,
    /// Why Apply is off, asked again whenever a box changes.
    why_not: Option<String>,
    /// The document's revision the review was taken at.
    revision: u64,
}

/// When the linked file was last looked at, and what its look found.
#[derive(Default)]
pub(crate) struct TokensWatch {
    cadence: crate::kits::updates::Cadence,
    /// What `changes` was counted for: the link's path, the file's stat, and
    /// the applied copy.
    key: Option<(String, Stat, String)>,
    pub(crate) changes: usize,
    /// *Later* on the pill: the file as it was then. A change to it grows the
    /// pill back.
    later: Option<(String, Stat)>,
}

/// What a one-shot import applies, with no review drawn: the MCP's
/// `import_tokens` and `mastik tokens import`.
pub(crate) struct OneShot {
    /// The ops of every row the review starts ticked, removals only when asked.
    pub ops: Vec<mastik_core::Operation>,
    pub added: usize,
    pub changed: usize,
    pub renamed: usize,
    pub removed: usize,
    /// The rows a kit's variable or style answers, which an import leaves to the kit.
    pub kit: usize,
    pub left_out: Vec<dtcg_in::LeftOut>,
}

/// Read `text` as DTCG tokens and work out what a one-shot import of it into
/// `doc` applies: the file's tokens that name no collection land in the one
/// named `collection`, else the first.
pub(crate) fn one_shot(
    doc: &mastik_core::Document,
    ids: &mut IdSource,
    text: &str,
    collection: Option<&str>,
    removals: bool,
) -> Result<OneShot, String> {
    let file = dtcg_in::parse(text).map_err(|r| format!("Not design tokens: {r}"))?;
    let t = doc.variables();
    let into = match collection {
        None => t.first_collection().id,
        Some(name) => t
            .collections()
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.id)
            .ok_or_else(|| {
                let there: Vec<String> = t
                    .collections()
                    .iter()
                    .map(|c| format!("`{}`", c.name))
                    .collect();
                format!(
                    "the document has no collection called `{name}`; it has {}",
                    there.join(", ")
                )
            })?,
    };
    let review = dtcg_in::review(doc, &file, into, ids)
        .map_err(|r| format!("The tokens cannot be read: {r}"))?;
    let ticked: Vec<bool> = review
        .rows
        .iter()
        .map(|r| r.ticked || (removals && r.change == Change::Removed))
        .collect();
    let ops = review.ops(doc, &ticked)?;
    let count = |c: Change| {
        review
            .rows
            .iter()
            .zip(&ticked)
            .filter(|(r, on)| **on && r.change == c)
            .count()
    };
    Ok(OneShot {
        added: count(Change::Added),
        changed: count(Change::Changed),
        renamed: count(Change::Renamed),
        removed: count(Change::Removed),
        kit: review
            .rows
            .iter()
            .filter(|r| r.change == Change::Kit)
            .count(),
        left_out: review.left_out.clone(),
        ops,
    })
}

/// What the linked file changed since it was last applied, counted against
/// `doc` with ids that are thrown away.
fn linked_changes(doc: &mastik_core::Document, link: &TokensLink) -> usize {
    let Some(text) = read_linked(Path::new(&link.path), MAX_READ) else {
        return 0;
    };
    let (Ok(file), Ok(old)) = (
        dtcg_in::parse(&text),
        dtcg_in::parse(&link.applied.to_string()),
    ) else {
        return 0;
    };
    let mut ids = IdSource::new(0x70C3);
    let into = link.into.unwrap_or(doc.variables().first_collection().id);
    match dtcg_in::review(doc, &file, into, &mut ids) {
        Ok(mut r) => {
            r.since(&file, &old);
            r.changes()
        }
        Err(_) => 0,
    }
}

impl MastikApp {
    /// *Import tokens…*: pick a `tokens.json` and open its review.
    pub(crate) fn import_tokens_action(&mut self) {
        let Some(path) = crate::platform::file_dialog::FileDialog::new()
            .add_filter("Design tokens", &["json"])
            .pick_file()
        else {
            return;
        };
        self.open_tokens_import(path, false);
    }

    /// *Export tokens…*: the document's variables and styles as a `tokens.json`,
    /// the file `mastik tokens export` writes.
    pub(crate) fn export_tokens_action(&mut self) {
        let Some(path) = crate::platform::file_dialog::FileDialog::new()
            .add_filter("Design tokens", &["json"])
            .set_file_name("tokens.json")
            .save_file()
        else {
            return;
        };
        let tokens = mastik_export::dtcg::tokens(&self.session.doc, None);
        let (name, _) = where_label(&path);
        match std::fs::write(&path, &tokens.json) {
            Ok(()) => self.session.info(match tokens.notes.len() {
                0 => format!("Exported “{name}”"),
                1 => format!("Exported “{name}” \u{b7} {}", tokens.notes[0]),
                n => format!("Exported “{name}” \u{b7} {n} things left out or changed"),
            }),
            Err(e) => self.session.info(format!("Could not write “{name}”: {e}")),
        }
    }

    /// *Unlink*: the document stops watching its tokens file.
    pub(crate) fn unlink_tokens(&mut self) {
        if self.session.doc.tokens_link().is_none() || self.refused_by_compare() {
            return;
        }
        let Some(link) = self.session.doc.tokens_link() else {
            return;
        };
        let (name, _) = where_label(Path::new(&link.path));
        self.session.doc.set_tokens_link(None);
        self.session.touched();
        self.session.info(format!("Unlinked “{name}”"));
    }

    /// The linked file's review of what changed since it was last applied.
    pub(crate) fn open_linked_tokens(&mut self) {
        if let Some(link) = self.session.doc.tokens_link() {
            let path = PathBuf::from(&link.path);
            self.open_tokens_import(path, true);
        }
    }

    /// Read `path` and open its review; a file that is not DTCG is refused on
    /// the status line with the first reason and where.
    /// The linked file's path came from the document, so it is read only as
    /// [`read_linked`] allows.
    pub(crate) fn open_tokens_import(&mut self, path: PathBuf, from_link: bool) {
        let (name, _) = where_label(&path);
        let text = match from_link {
            true => read_linked(&path, MAX_READ).ok_or_else(|| "not a local file".to_string()),
            false => std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(tokens_text),
        };
        match text {
            Ok(text) => self.open_tokens_text(path, text, true, from_link),
            Err(e) => self.session.info(format!("Could not read “{name}”: {e}")),
        }
    }

    /// Open the review of `text`, read from `path` — a real file when
    /// `linkable`, a dropped file's name when not.
    pub(crate) fn open_tokens_text(
        &mut self,
        path: PathBuf,
        text: String,
        linkable: bool,
        from_link: bool,
    ) {
        if self.refused_by_compare() {
            return;
        }
        let (name, _) = where_label(&path);
        let file = match dtcg_in::parse(&text) {
            Ok(f) => f,
            Err(r) => {
                self.session
                    .info(format!("“{name}” is not design tokens: {r}"));
                return;
            }
        };
        let held = self.session.doc.tokens_link().cloned();
        // A linked file lands where it was applied, whichever collection is on show.
        let into = held
            .as_ref()
            .and_then(|l| l.into)
            .filter(|c| from_link && self.session.doc.variables().collection(*c).is_some())
            .unwrap_or_else(|| self.shown_collection());
        let review = match self.tokens_review(&file, into, from_link) {
            Ok(r) => r,
            Err(r) => {
                self.session.info(format!("“{name}” cannot be read: {r}"));
                return;
            }
        };
        let same = held
            .as_ref()
            .is_some_and(|l| Path::new(&l.path) == path.as_path());
        self.palette = None;
        self.context_menu = None;
        self.open_menu = crate::app::TopMenu::None;
        let ticked = review.rows.iter().map(|r| r.ticked).collect();
        let mut t = TokensImport {
            path,
            text,
            into,
            review,
            ticked,
            filter: None,
            collapsed: HashSet::new(),
            link: linkable && (held.is_none() || same),
            linkable,
            from_link,
            why_not: None,
            revision: self.session.revision(),
        };
        t.why_not = self.tokens_why_not(&t);
        self.modals.tokens_import = Some(t);
    }

    /// The review of `file` landing in `into` against the document as it is now;
    /// a linked review shows only what changed since the link was applied.
    fn tokens_review(
        &mut self,
        file: &dtcg_in::File,
        into: mastik_core::variable::CollectionId,
        from_link: bool,
    ) -> Result<Review, String> {
        let mut review = dtcg_in::review(&self.session.doc, file, into, &mut self.session.ids)
            .map_err(|r| r.to_string())?;
        if from_link
            && let Some(l) = self.session.doc.tokens_link()
            && let Ok(old) = dtcg_in::parse(&l.applied.to_string())
        {
            review.since(file, &old);
        }
        Ok(review)
    }

    /// Take the review again when the document moved under it (an agent's edit,
    /// an undo), so Apply writes over the variables as they are now and not as
    /// they were when it opened; a row keeps its tick by what it is. `false`
    /// when the file no longer lands, which closes the review, saying why.
    fn refresh_tokens_review(&mut self, t: &mut TokensImport) -> bool {
        let revision = self.session.revision();
        if t.revision == revision {
            return true;
        }
        t.revision = revision;
        let (name, _) = where_label(&t.path);
        let fresh = dtcg_in::parse(&t.text)
            .map_err(|r| r.to_string())
            .and_then(|file| self.tokens_review(&file, t.into, t.from_link));
        let review = match fresh {
            Ok(r) => r,
            Err(r) => {
                self.session.info(format!("“{name}” cannot be read: {r}"));
                return false;
            }
        };
        let key = |r: &Row| (r.change, r.group.clone(), r.name.clone());
        let old: Vec<_> = (t.review.rows.iter().map(key))
            .zip(t.ticked.iter().copied())
            .collect();
        t.ticked = review
            .rows
            .iter()
            .map(|r| {
                let k = key(r);
                old.iter()
                    .find(|(o, _)| *o == k)
                    .map_or(r.ticked, |(_, on)| *on)
            })
            .collect();
        t.review = review;
        t.why_not = self.tokens_why_not(t);
        true
    }

    /// Whether a compare holds the document read-only, saying so: the guard for
    /// a door that writes the document outside `apply` (the tokens link, a kit's
    /// mark and its publish), past the session's own refusal.
    pub(crate) fn refused_by_compare(&mut self) -> bool {
        let comparing = self.session.compare.is_some();
        if comparing {
            self.session.fail(crate::versions::compare::READ_ONLY);
        }
        comparing
    }

    fn tokens_why_not(&self, t: &TokensImport) -> Option<String> {
        if ticked_count(t) == 0 {
            return None;
        }
        t.review.ops(&self.session.doc, &t.ticked).err()
    }

    /// Apply the ticked rows as one undo step and record the link.
    fn commit_tokens_import(&mut self, t: &TokensImport) {
        if self.refused_by_compare() {
            return;
        }
        let (name, _) = where_label(&t.path);
        let ops = match t.review.ops(&self.session.doc, &t.ticked) {
            Ok(ops) => ops,
            Err(why) => {
                self.session.info(why);
                return;
            }
        };
        let n = ticked_count(t);
        let mut said = None;
        if !ops.is_empty() {
            self.finish_text_first();
            self.session.name_step("Import tokens", icon::IMPORT);
            if !self.session.commit(Transaction(ops)) {
                self.session.info(format!("“{name}” could not be applied"));
                return;
            }
            said = Some(format!(
                "Imported {} from “{name}” \u{b7} Ctrl+Z to undo",
                changes_label(n)
            ));
        }
        let held = self.session.doc.tokens_link().cloned();
        let same = held
            .as_ref()
            .is_some_and(|l| Path::new(&l.path) == t.path.as_path());
        if t.link && t.linkable {
            if let Ok(applied) = serde_json::from_str::<serde_json::Value>(&t.text) {
                let link = TokensLink {
                    path: t.path.to_string_lossy().into_owned(),
                    applied,
                    into: Some(t.into),
                };
                if held.as_ref() != Some(&link) {
                    self.session.doc.set_tokens_link(Some(link));
                    self.session.touched();
                }
                if said.is_none() {
                    said = Some(format!("Linked “{name}”"));
                }
            }
        } else if same {
            self.session.doc.set_tokens_link(None);
            self.session.touched();
            said.get_or_insert_with(|| format!("Unlinked “{name}”"));
        }
        self.tokens_watch.key = None;
        if let Some(s) = said {
            self.session.info(s);
        }
    }

    /// Look at the linked file every [`WATCH_EVERY`] seconds and when the window
    /// regains the focus; a difference in its time or size recounts what it
    /// changed since it was last applied.
    pub(crate) fn watch_tokens(&mut self, ctx: &egui::Context) {
        let (now, focused) = ctx.input(|i| (i.time, i.viewport().focused.unwrap_or(true)));
        let regained = self.tokens_watch.cadence.regained(focused);
        let Some(link) = self.session.doc.tokens_link() else {
            self.tokens_watch.changes = 0;
            self.tokens_watch.key = None;
            return;
        };
        let moved = self
            .tokens_watch
            .key
            .as_ref()
            .is_none_or(|(p, _, _)| *p != link.path);
        if let Some(wait) = self.tokens_watch.cadence.wait(now, regained || moved) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return;
        }
        let stat = on_disk(Path::new(&link.path));
        let key = (link.path.clone(), stat, link.applied.to_string());
        if self.tokens_watch.key.as_ref() != Some(&key) {
            self.tokens_watch.changes = linked_changes(&self.session.doc, link);
            self.tokens_watch.key = Some(key);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(WATCH_EVERY));
    }

    /// The pill beside the save state, before the kit pill: *tokens.json · 4
    /// changes*, or after *Later* its glyph and count. A click opens the review.
    pub(crate) fn tokens_pill(&mut self, ui: &mut egui::Ui) {
        let n = self.tokens_watch.changes;
        let Some(link) = self.session.doc.tokens_link() else {
            return;
        };
        if n == 0 {
            return;
        }
        let path = link.path.clone();
        let (name, _) = where_label(Path::new(&path));
        // The stat the watch last read, not a fresh one every frame.
        let seen = self.tokens_watch.key.as_ref().map(|(_, s, _)| *s);
        let quiet = self
            .tokens_watch
            .later
            .as_ref()
            .is_some_and(|(p, s)| *p == path && Some(*s) == seen);
        let text = match quiet {
            true => n.to_string(),
            false => format!("{name} \u{b7} {}", changes_label(n)),
        };
        // The kit update pill's face: lit while the changes wait unreviewed, at
        // rest once put off with *Later*.
        let state = FieldButton::on_if(!quiet);
        let resp = ui::toolbar_pill(ui, icon::IMPORT, &text, state).on_hover_text(format!(
            "{name} changed since it was last applied \u{b7} click to review"
        ));
        if resp.clicked() {
            self.open_linked_tokens();
        }
    }

    /// Draw the open review and answer its keys and clicks. A modal with a clear
    /// backdrop, as batch rename's: a click outside or `Escape` cancels.
    pub(crate) fn tokens_import_ui(&mut self, ctx: &egui::Context, canvas: egui::Rect) {
        let Some(mut t) = self.modals.tokens_import.take() else {
            return;
        };
        if ui::modal_escaped(ctx) || !self.refresh_tokens_review(&mut t) {
            return;
        }
        let enter = ui::card_enter(ctx);
        let mut act = Act::None;
        let mut changed = false;
        let hold = crate::ui::CardHold::Modal;
        let clicked_away =
            crate::ui::movable_canvas_card(ctx, "tokens-import", canvas, W, hold, |ui| {
                if head(ui, &t.path) {
                    act = Act::Cancel;
                }
                filters(ui, &t.review, &mut t.filter);
                ui::card_rule(ui);
                changed |= list(ui, &t.review, &mut t.ticked, t.filter, &mut t.collapsed);
                if let Some(note) = note(&t.review) {
                    ui::card_rule(ui);
                    note_row(ui, &note);
                }
                ui::card_rule(ui);
                if let Some(a) = foot(ui, &mut t) {
                    act = a;
                }
            });
        if clicked_away {
            return;
        }
        if changed {
            t.why_not = self.tokens_why_not(&t);
        }
        if enter && t.why_not.is_none() && matches!(act, Act::None) {
            act = Act::Apply;
        }
        match act {
            Act::Cancel => {}
            Act::Later => {
                let path = t.path.to_string_lossy().into_owned();
                let stat = on_disk(&t.path);
                self.tokens_watch.later = Some((path, stat));
            }
            Act::Apply if t.why_not.is_none() => {
                self.commit_tokens_import(&t);
                ctx.request_repaint();
            }
            _ => self.modals.tokens_import = Some(t),
        }
    }
}

enum Act {
    None,
    Apply,
    Cancel,
    Later,
}

fn ticked_count(t: &TokensImport) -> usize {
    t.review
        .rows
        .iter()
        .zip(&t.ticked)
        .filter(|(r, on)| **on && r.change != Change::Kit)
        .count()
}

fn changes_label(n: usize) -> String {
    match n {
        1 => "1 change".to_string(),
        n => format!("{n} changes"),
    }
}

/// A change's tag: its sign, ground and ink.
fn tag(c: Change) -> (&'static str, egui::Color32, egui::Color32) {
    use crate::versions::compare::{ADDED, ADDED_INK, CHANGED, CHANGED_INK, REMOVED, REMOVED_INK};
    match c {
        Change::Added => ("+", ADDED, ADDED_INK),
        Change::Removed => ("\u{2212}", REMOVED, REMOVED_INK),
        Change::Changed => ("~", CHANGED, CHANGED_INK),
        Change::Renamed => ("\u{2192}", color::text_a(77), color::text()),
        Change::Kit => ("K", color::text_a(40), theme::text::muted()),
    }
}

/// The title row: the canvas card's head with where the file is beside
/// *Import tokens*; true when its close button is clicked.
fn head(ui: &mut egui::Ui, path: &Path) -> bool {
    let (name, dirs) = where_label(path);
    let place = match dirs.is_empty() {
        true => name,
        false => format!("{name} \u{b7} {dirs}"),
    };
    crate::ui::card_head_noted(ui, W, "Import tokens", Some(&place))
}

/// The buttons that filter the list and carry the counts, *All* first: each a
/// [`ui::button_face`], `On` while it is the filter.
fn filters(ui: &mut egui::Ui, r: &Review, filter: &mut Option<Change>) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(W, ui::CONTROL_H + 10.0), egui::Sense::hover());
    let count = |c: Change| r.rows.iter().filter(|x| x.change == c).count();
    let chips = [
        (None, "All".to_string(), r.rows.len()),
        (
            Some(Change::Changed),
            "Changed".to_string(),
            count(Change::Changed),
        ),
        (
            Some(Change::Added),
            "Added".to_string(),
            count(Change::Added),
        ),
        (
            Some(Change::Renamed),
            "Renamed".to_string(),
            count(Change::Renamed),
        ),
        (
            Some(Change::Removed),
            "Removed".to_string(),
            count(Change::Removed),
        ),
        (Some(Change::Kit), "Kit's".to_string(), count(Change::Kit)),
    ];
    let mut x = rect.left() + PAD;
    let y = rect.top() + 2.0;
    let font = egui::FontId::proportional(ui::CONTROL_PT);
    for (which, label, n) in chips {
        if which.is_some() && n == 0 {
            continue;
        }
        let on = *filter == which;
        let text = format!("{label} {n}");
        // Placeholder ink, so the galley takes the face's at paint.
        let g = ui.fonts_mut(|f| f.layout_no_wrap(text, font.clone(), egui::Color32::PLACEHOLDER));
        let sign = which.map(tag);
        let sign_w = if sign.is_some() { 12.0 } else { 0.0 };
        let w = ui::FIELD_PAD_X + sign_w + g.size().x + ui::FIELD_PAD_X;
        let chip = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, ui::CONTROL_H));
        let mut slot = ui.new_child(
            egui::UiBuilder::new()
                .scope_id(ui.scope_id().with(("tokens-chip", label.as_str())))
                .max_rect(chip),
        );
        let (_, resp, ink) = ui::button_face(&mut slot, chip.size(), FieldButton::on_if(on));
        let p = ui.painter();
        if let Some((s, bg, _)) = sign {
            let dot = if which == Some(Change::Renamed) {
                color::text()
            } else {
                bg
            };
            p.text(
                egui::pos2(chip.left() + 9.0 + 4.0, chip.center().y),
                egui::Align2::CENTER_CENTER,
                s,
                egui::FontId::proportional(ui::SMALL_PT),
                dot,
            );
        }
        p.galley(
            egui::pos2(
                chip.left() + 9.0 + sign_w,
                chip.center().y - g.size().y / 2.0,
            ),
            g,
            ink,
        );
        if resp.clicked() {
            *filter = which;
        }
        x += w + 6.0;
    }
}

/// The value columns' width for `n` modes: as wide as [`COL_W`], narrower when
/// many share the row.
fn col_w(n: usize) -> f32 {
    let n = n.max(1) as f32;
    let room = W - 2.0 * GAP - BOX_W - 180.0 - GAP * (n + 1.0);
    (room / n).clamp(72.0, COL_W)
}

/// The header, then the rows under their group headers, a closed group's
/// hidden; true when a box changed.
fn list(
    ui: &mut egui::Ui,
    r: &Review,
    ticked: &mut [bool],
    filter: Option<Change>,
    collapsed: &mut HashSet<String>,
) -> bool {
    let cw = col_w(r.columns.len());
    let (head, _) = ui.allocate_exact_size(egui::vec2(W, 28.0), egui::Sense::hover());
    let p = ui.painter();
    let font = egui::FontId::proportional(ui::EYEBROW_PT);
    let y = head.center().y + 2.0;
    let name_x = head.left() + GAP + ROW_IN + BOX_W + GAP;
    ui::paint_eyebrow(p, egui::pos2(name_x, y), egui::Align2::LEFT_CENTER, "Token");
    let cols_x = head.right() - GAP - ROW_IN - (cw + GAP) * r.columns.len() as f32 + GAP;
    for (i, c) in r.columns.iter().enumerate() {
        let mut job = egui::text::LayoutJob::simple_singleline(
            c.to_uppercase(),
            font.clone(),
            theme::text::faint(),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(cw);
        let g = ui.fonts_mut(|f| f.layout_job(job));
        ui.painter().galley(
            egui::pos2(cols_x + (cw + GAP) * i as f32, y - g.size().y / 2.0),
            g,
            theme::text::faint(),
        );
    }
    let shown: Vec<usize> = (0..r.rows.len())
        .filter(|i| filter.is_none_or(|f| r.rows[*i].change == f))
        .collect();
    let mut changed = false;
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: GAP as i8,
            right: GAP as i8,
            top: 0,
            bottom: 6,
        })
        .show(ui, |ui| {
            if shown.is_empty() {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(W - 2.0 * GAP, ROW_H), egui::Sense::hover());
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(rect.with_min_x(rect.left() + ROW_IN))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| {
                        ui::empty_note(
                            ui,
                            "Nothing to change: the document already holds what the file says",
                        )
                    },
                );
                return;
            }
            ui::fit_scroll(ui, "tokens-import-list", LIST_H, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let mut group: Option<&str> = None;
                let mut toggle = None;
                for (n, i) in shown.iter().enumerate() {
                    let row = &r.rows[*i];
                    if group != Some(row.group.as_str()) {
                        group = Some(row.group.as_str());
                        if !row.group.is_empty() {
                            let count = shown[n..]
                                .iter()
                                .take_while(|j| r.rows[**j].group == row.group)
                                .count();
                            let open = !collapsed.contains(&row.group);
                            if group_head(ui, &row.group, count, open) {
                                toggle = Some(row.group.clone());
                            }
                        }
                    }
                    if collapsed.contains(&row.group) {
                        continue;
                    }
                    if row_ui(ui, row, &mut ticked[*i], cw, cols_x) {
                        changed = true;
                    }
                }
                // Alt-click closes or opens every group, as in the variables panel.
                if let Some(g) = toggle {
                    let all = || {
                        r.rows
                            .iter()
                            .map(|x| x.group.clone())
                            .filter(|g| !g.is_empty())
                    };
                    match (ui.input(|i| i.modifiers.alt), collapsed.contains(&g)) {
                        (true, true) => collapsed.clear(),
                        (true, false) => collapsed.extend(all()),
                        (false, true) => _ = collapsed.remove(&g),
                        (false, false) => _ = collapsed.insert(g),
                    }
                }
                ui::keep_focus_in_view(ui);
            });
        });
    changed
}

/// A group's header: its caret, name and the count of rows on show; true when
/// clicked.
fn group_head(ui: &mut egui::Ui, name: &str, count: usize, open: bool) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(W - 2.0 * GAP, GROUP_H), egui::Sense::click());
    let p = ui.painter();
    ui::list_row_ground(p, rect, false, resp.hovered());
    let y = rect.center().y;
    ui::fold_caret(
        p,
        egui::pos2(rect.left() + ROW_IN, y),
        open,
        theme::text::faint(),
    );
    let label = p.text(
        egui::pos2(rect.left() + ROW_IN + 18.0, y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(ui::SMALL_PT),
        theme::text::dim(),
    );
    p.text(
        egui::pos2(label.right() + 6.0, y),
        egui::Align2::LEFT_CENTER,
        count.to_string(),
        egui::FontId::proportional(ui::CAPTION_PT),
        theme::text::faint(),
    );
    resp.clicked()
}

/// One row: its box, tag, name and second line, and a value per mode; true when
/// its box was clicked.
fn row_ui(ui: &mut egui::Ui, row: &Row, on: &mut bool, cw: f32, cols_x: f32) -> bool {
    let h = if row.sub.is_some() { ROW_H2 } else { ROW_H };
    let kit = row.change == Change::Kit;
    let sense = if kit {
        egui::Sense::hover()
    } else {
        egui::Sense::click()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(W - 2.0 * GAP, h), sense);
    let fade = |c: egui::Color32| match (kit, *on) {
        (true, _) => c.gamma_multiply(ui::TICK_DEAD_FADE),
        (false, false) => c.gamma_multiply(ui::UNTICKED_FADE),
        (false, true) => c,
    };
    let p = ui.painter();
    ui::list_row_ground(p, rect, false, resp.hovered() && !kit);
    let y = rect.center().y;
    // The box; a kit's row has a dead one, as a `ui::Tick::Dead` row does.
    let at = egui::pos2(rect.left() + ROW_IN + ui::TICK_BOX / 2.0, y);
    let tick = match kit {
        true => ui::Tick::Dead,
        false => ui::Tick::Open(*on),
    };
    ui::paint_tick(p, at, tick, resp.hovered());
    // The tag, the name and its second line.
    let x = rect.left() + ROW_IN + BOX_W + GAP;
    let line_y = if row.sub.is_some() {
        rect.top() + 13.0
    } else {
        y
    };
    let (sign, bg, ink) = tag(row.change);
    let t = egui::Rect::from_center_size(egui::pos2(x + 8.0, line_y), egui::vec2(16.0, 16.0));
    p.rect_filled(t, 3.0, fade(bg));
    p.text(
        t.center(),
        egui::Align2::CENTER_CENTER,
        sign,
        egui::FontId::proportional(ui::SMALL_PT),
        fade(ink),
    );
    let name_w = cols_x - GAP - (x + 23.0) - 4.0;
    let mut job = egui::text::LayoutJob::simple_singleline(
        row.name.clone(),
        egui::FontId::proportional(ui::CONTROL_PT),
        fade(color::text()),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(name_w);
    let g = ui.fonts_mut(|f| f.layout_job(job));
    // The whole text of whatever cut-short piece the pointer is on.
    let mut tip = None;
    let at = egui::pos2(x + 23.0, line_y - g.size().y / 2.0);
    if g.elided && ui.rect_contains_pointer(egui::Rect::from_min_size(at, g.size())) {
        tip = Some(row.name.clone());
    }
    p.galley(at, g, color::text());
    if let Some(sub) = &row.sub {
        let mut job = egui::text::LayoutJob::simple_singleline(
            sub.clone(),
            egui::FontId::proportional(ui::CAPTION_PT),
            fade(theme::text::dim()),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(name_w);
        let g = ui.fonts_mut(|f| f.layout_job(job));
        let at = egui::pos2(x + 23.0, rect.top() + 21.0);
        if g.elided && ui.rect_contains_pointer(egui::Rect::from_min_size(at, g.size())) {
            tip = Some(sub.clone());
        }
        p.galley(at, g, color::text());
    }
    // A value per mode: the old one struck through beside the new.
    for (i, c) in row.cells.iter().enumerate() {
        let cx = cols_x + (cw + GAP) * i as f32;
        let mut at = cx;
        let right = cx + cw;
        if let Some(old) = &c.old {
            at = value(ui, old, at, line_y, right, true, fade, &mut tip);
            at += 5.0;
        }
        if let Some(new) = &c.new {
            value(ui, new, at, line_y, right, false, fade, &mut tip);
        }
    }
    let clicked = resp.clicked() && !kit;
    if clicked {
        *on = !*on;
    }
    if let Some(tip) = tip {
        resp.on_hover_text_at_pointer(tip);
    } else if kit {
        resp.on_hover_text("A kit's variable or style changes through the kit's own update");
    }
    clicked
}

/// A swatch and a value from `x`, cut at `right`; struck and dim when `old`.
/// Returns where it ended, and sets `tip` to the whole value when it is cut
/// short under the pointer.
#[allow(clippy::too_many_arguments)]
fn value(
    ui: &egui::Ui,
    s: &Shown,
    mut x: f32,
    y: f32,
    right: f32,
    old: bool,
    fade: impl Fn(egui::Color32) -> egui::Color32,
    tip: &mut Option<String>,
) -> f32 {
    let p = ui.painter();
    if let Some(c) = s.swatch {
        let rgba = c.to_rgba8();
        let sw = egui::Rect::from_min_size(egui::pos2(x, y - 5.5), egui::vec2(11.0, 11.0));
        p.rect_filled(
            sw,
            2.0,
            fade(egui::Color32::from_rgba_unmultiplied(
                rgba.r, rgba.g, rgba.b, rgba.a,
            )),
        );
        p.rect_stroke(
            sw,
            2.0,
            egui::Stroke::new(1.0, color::text_a(30)),
            egui::StrokeKind::Inside,
        );
        x += 16.0;
    }
    let ink = if old {
        theme::text::faint()
    } else {
        theme::text::strong()
    };
    let fmt = egui::TextFormat {
        strikethrough: if old {
            egui::Stroke::new(1.0, fade(theme::text::faint()))
        } else {
            egui::Stroke::NONE
        },
        ..egui::TextFormat::simple(egui::FontId::proportional(ui::SMALL_PT), fade(ink))
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(&s.text, 0.0, fmt);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - x).max(10.0));
    let g = ui.fonts_mut(|f| f.layout_job(job));
    let w = g.size().x;
    let at = egui::pos2(x, y - g.size().y / 2.0);
    if g.elided && ui.rect_contains_pointer(egui::Rect::from_min_size(at, g.size())) {
        *tip = Some(s.text.clone());
    }
    p.galley(at, g, color::text());
    x + w
}

/// What the review cannot apply and what it leaves alone, in one sentence or
/// two: tokens left out, the document's modes the file lacks.
fn note(r: &Review) -> Option<String> {
    let mut out = Vec::new();
    if !r.left_out.is_empty() {
        let named: Vec<String> = r
            .left_out
            .iter()
            .take(3)
            .map(|l| format!("{} ({})", l.path, l.ty))
            .collect();
        let more = r.left_out.len().saturating_sub(3);
        let list = match (named.as_slice(), more) {
            ([one], 0) => one.clone(),
            (many, 0) => {
                let (last, rest) = many.split_last().expect("not empty");
                format!("{} and {last}", rest.join(", "))
            }
            (many, n) => format!("{} and {n} more", many.join(", ")),
        };
        let n = r.left_out.len();
        out.push(format!(
            "{} left out: {list} {} no variable or style here.",
            ui::count(n, "token"),
            if n == 1 { "has" } else { "have" }
        ));
    }
    match r.kept_modes.as_slice() {
        [] => {}
        [one] => out.push(format!(
            "The file has no {one} mode; its values here are kept."
        )),
        many => out.push(format!(
            "The file has no {} modes; their values here are kept.",
            many.join(", ")
        )),
    }
    (!out.is_empty()).then(|| out.join(" "))
}

fn note_row(ui: &mut egui::Ui, note: &str) {
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: PAD as i8,
            right: PAD as i8,
            top: 9,
            bottom: 9,
        })
        .show(ui, |ui| {
            ui.set_width(W - 2.0 * PAD);
            ui::note_line(ui, icon::INFO, theme::text::dim(), note, None);
        });
}

/// The canvas card's footer (`ui::card_foot_with`): *Keep this file linked*
/// on the left, then *Cancel* (or *Later*) and *Apply N changes*, a refusal
/// written to the buttons' left and worn as Apply's tooltip.
fn foot(ui: &mut egui::Ui, t: &mut TokensImport) -> Option<Act> {
    let n = ticked_count(t);
    let go = match n {
        0 => "Done".to_string(),
        n => format!("Apply {}", changes_label(n)),
    };
    let state = match &t.why_not {
        None => FieldButton::Primary,
        Some(_) => FieldButton::Disabled,
    };
    let back = if t.from_link { "Later" } else { "Cancel" };
    let buttons = [(back, FieldButton::Off), (go.as_str(), state)];
    let why_not = t.why_not.as_deref();
    let (linkable, link) = (t.linkable, &mut t.link);
    let lead = |ui: &mut egui::Ui, row: egui::Rect| {
        if linkable {
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(row.with_max_x(row.center().x))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            ui::tick_box(&mut child, "Keep this file linked", "", link);
        }
        if let Some(why) = why_not {
            let right = row.right() - crate::ui::footer_row_w(ui, &buttons) - 8.0;
            let mut job = egui::text::LayoutJob::simple_singleline(
                why.to_owned(),
                egui::FontId::proportional(ui::CAPTION_PT),
                color::warn(),
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(right - row.center().x);
            let g = ui.fonts_mut(|f| f.layout_job(job));
            ui.painter().galley(
                egui::pos2(right - g.size().x, row.center().y - g.size().y / 2.0),
                g,
                color::warn(),
            );
        }
    };
    match crate::ui::card_foot_with(ui, W, &buttons, why_not, lead) {
        Some(0) => Some(if t.from_link { Act::Later } else { Act::Cancel }),
        Some(_) => Some(Act::Apply),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r##"{
  "$extensions": { "io.github.fadion.mastik": { "modes": [{ "name": "Light" }, { "name": "Dark" }] } },
  "brand": {
    "500": { "$type": "color", "$value": "#6d8cd9",
      "$extensions": { "io.github.fadion.mastik": { "modes": { "Light": "#6d8cd9", "Dark": "#8ba5e0" } } } }
  },
  "space": { "$type": "dimension", "gutter": { "$value": { "value": 24, "unit": "px" } } }
}"##;

    fn app() -> (egui::Context, MastikApp) {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let app = MastikApp::headless(&ctx);
        (ctx, app)
    }

    fn temp_file(tag: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mastik-tokens-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tokens.json");
        std::fs::write(&path, text).unwrap();
        path
    }

    /// Apply the open review as its boxes stand.
    fn apply(app: &mut MastikApp) {
        let t = app.modals.tokens_import.take().expect("the review is open");
        assert_eq!(t.why_not, None);
        app.commit_tokens_import(&t);
    }

    /// The review opens on a file's rows, its modes added; Apply is one undo
    /// step named *Import tokens*, and the file is linked.
    #[test]
    fn apply_is_one_undo_step_and_links_the_file() {
        let (_ctx, mut app) = app();
        let path = temp_file("apply", FILE);
        app.open_tokens_import(path.clone(), false);
        let t = app.modals.tokens_import.as_ref().expect("opened");
        let names: Vec<&str> = t.review.rows.iter().map(|r| r.name.as_str()).collect();
        assert!(
            names.contains(&"brand.500") && names.contains(&"space.gutter"),
            "{names:?}"
        );
        assert!(t.link, "linking is on for a document linked to nothing");
        apply(&mut app);
        let doc = &app.session.doc;
        assert_eq!(doc.variables().modes().count(), 2);
        assert!(doc.variables().by_name("brand/500").is_some());
        let link = doc.tokens_link().expect("linked");
        assert_eq!(Path::new(&link.path), path.as_path());
        assert!(app.session.undo());
        assert!(
            app.session.doc.variables().is_empty(),
            "one step takes it all back"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// The link outside undo: unticking *Keep this file linked* on the linked
    /// file drops the link; importing another file with the box off keeps the
    /// link it had; and *Done* with no row ticked still records the link and
    /// adds no undo step.
    ///
    /// flip: `commit_tokens_import` unlinking on `!same` → fails at "unlinked".
    #[test]
    fn the_link_is_dropped_kept_or_recorded_as_the_box_says() {
        let (_ctx, mut app) = app();
        let path = temp_file("link", FILE);
        let other = temp_file("link-other", FILE);
        // Done with nothing ticked: linked, no step.
        app.open_tokens_import(path.clone(), false);
        let t = app.modals.tokens_import.as_mut().expect("opened");
        t.ticked.iter_mut().for_each(|on| *on = false);
        let t = app.modals.tokens_import.take().unwrap();
        app.commit_tokens_import(&t);
        let link = app.session.doc.tokens_link().expect("Done links the file");
        assert_eq!(Path::new(&link.path), path.as_path());
        assert!(!app.session.undo(), "no undo step");
        // Another file, the box off: the first file's link stays.
        app.open_tokens_import(other.clone(), false);
        app.modals.tokens_import.as_mut().unwrap().link = false;
        apply(&mut app);
        let link = app.session.doc.tokens_link().expect("still linked");
        assert_eq!(Path::new(&link.path), path.as_path(), "the first file's");
        // The linked file, the box off: unlinked.
        app.open_tokens_import(path.clone(), false);
        app.modals.tokens_import.as_mut().unwrap().link = false;
        apply(&mut app);
        assert!(app.session.doc.tokens_link().is_none(), "unlinked");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        let _ = std::fs::remove_dir_all(other.parent().unwrap());
    }

    /// An edit made while the review is open (an agent's) survives Apply: the
    /// review is taken again against the document as it now is.
    /// flip: `tokens_import_ui` not calling `refresh_tokens_review` → fails at
    /// "the agent's description".
    #[test]
    fn an_edit_made_while_the_review_is_open_survives_apply() {
        let (ctx, mut app) = app();
        let path = temp_file("stale", FILE);
        app.open_tokens_import(path.clone(), false);
        apply(&mut app);
        std::fs::write(&path, FILE.replace("#6d8cd9", "#ff0000")).unwrap();
        app.open_tokens_import(path.clone(), false);
        let mut var = app
            .session
            .doc
            .variables()
            .by_name("brand/500")
            .unwrap()
            .clone();
        var.description = "set by an agent".into();
        let before = var.cells.clone();
        assert!(
            app.session
                .commit(Transaction(vec![mastik_core::Operation::SetVariable {
                    var
                }]))
        );
        let canvas = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(1200.0, 760.0));
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.tokens_import_ui(ui.ctx(), canvas)
        });
        apply(&mut app);
        let var = app.session.doc.variables().by_name("brand/500").unwrap();
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        assert_eq!(
            var.description, "set by an agent",
            "the agent's description"
        );
        assert_ne!(var.cells, before, "the file's colour lands too");
    }

    /// A linked file edited elsewhere is counted on the next look, and its pill's
    /// review opens on it. That the review keeps only what the file changed is
    /// `dtcg_in`'s `since`, pinned in that crate's tests.
    #[test]
    fn a_linked_file_changed_on_disk_is_counted() {
        let (ctx, mut app) = app();
        let path = temp_file("watch", FILE);
        app.open_tokens_import(path.clone(), false);
        apply(&mut app);
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| app.watch_tokens(ui.ctx()));
        assert_eq!(app.tokens_watch.changes, 0, "just applied");
        std::fs::write(&path, FILE.replace("\"value\": 24", "\"value\": 32")).unwrap();
        // The next look, which a stat difference would bring; forced here, since
        // the size did not change and the clock may not have.
        app.tokens_watch.key = None;
        app.tokens_watch.cadence.look_now();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| app.watch_tokens(ui.ctx()));
        assert_eq!(app.tokens_watch.changes, 1);
        app.open_linked_tokens();
        let t = app.modals.tokens_import.as_ref().expect("opened");
        assert!(t.from_link);
        let names: Vec<&str> = t.review.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["space.gutter"]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// A linked file's review lands where the link was applied, not in the
    /// collection on show: its colour is changed in place, not minted again there.
    /// flip: `open_tokens_text` landing a linked review in `shown_collection()` →
    /// fails at "one brand/500".
    #[test]
    fn a_linked_review_lands_where_the_link_was_applied() {
        use mastik_core::variable::{Collection, Mode};
        let (_ctx, mut app) = app();
        let path = temp_file("landing", FILE);
        app.open_tokens_import(path.clone(), false);
        apply(&mut app);
        let theme = app.session.doc.variables().first_collection().id;
        let ids = &mut app.session.ids;
        let (spacing, base, gap) = (ids.mint_collection(), ids.mint_mode(), ids.mint_var());
        assert!(app.session.commit(Transaction(vec![
            mastik_core::Operation::AddCollection {
                collection: Collection {
                    id: spacing,
                    name: "Spacing".into(),
                    modes: vec![Mode {
                        id: base,
                        name: "Base".into(),
                    }],
                    breakpoints: None,
                },
                index: 1,
            },
            mastik_core::Operation::AddVariable {
                var: mastik_core::Variable {
                    id: gap,
                    name: "gap".into(),
                    kind: mastik_core::VarKind::Number,
                    cells: [(base, mastik_core::Cell::Number(4.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ])));
        app.open_scope(gap);
        assert_eq!(app.shown_collection(), spacing, "Spacing is on show");
        std::fs::write(&path, FILE.replace("#6d8cd9", "#ff0000")).unwrap();
        app.open_linked_tokens();
        apply(&mut app);
        let t = app.session.doc.variables();
        let brands: Vec<_> = t.iter().filter(|v| v.name == "brand/500").collect();
        assert_eq!(brands.len(), 1, "one brand/500");
        assert_eq!(t.collection_of(brands[0].id).map(|c| c.id), Some(theme));
        assert_eq!(brands[0].cells.len(), 2, "its Light and Dark");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// The review draws frame after frame without closing itself, its rows under
    /// their group headers, and `Escape` closes it applying nothing.
    #[test]
    fn the_review_draws_until_escape() {
        let (ctx, mut app) = app();
        let path = temp_file("draw", FILE);
        app.open_tokens_import(path.clone(), false);
        let canvas = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(1200.0, 760.0));
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1320.0, 820.0),
                )),
                events,
                ..Default::default()
            };
            // As `frame_body` does: the open review asks for the modal's press.
            let _ = ctx.run_ui(input, |ui| {
                crate::ui::keep_modal_escape(ui.ctx());
                crate::ui::claim_popup_escape(ui.ctx());
                app.tokens_import_ui(ui.ctx(), canvas)
            });
        };
        for _ in 0..4 {
            frame(&mut app, vec![]);
        }
        assert!(app.modals.tokens_import.is_some(), "still open");
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, vec![escape]);
        assert!(app.modals.tokens_import.is_none());
        assert!(app.session.doc.variables().is_empty(), "nothing applied");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// The list's tick boxes stand in one column with the footer's, at the card's
    /// inset.
    /// flip: `ROW_IN` at 8 → fails at "one column".
    #[test]
    fn the_list_boxes_line_up_with_the_footers() {
        let (ctx, mut app) = app();
        let path = temp_file("align", FILE);
        app.open_tokens_import(path.clone(), false);
        let canvas = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(1200.0, 760.0));
        let mut shapes = Vec::new();
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1320.0, 820.0),
                )),
                ..Default::default()
            };
            shapes = ctx
                .run_ui(input, |ui| app.tokens_import_ui(ui.ctx(), canvas))
                .shapes;
        }
        let side = ui::TICK_BOX;
        let mut lefts: Vec<f32> = shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if (r.rect.width() - side).abs() < 0.01 => Some(r.rect.left()),
                _ => None,
            })
            .collect();
        assert!(lefts.len() >= 2, "the fixture: rows and the footer's box");
        lefts.sort_by(f32::total_cmp);
        lefts.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        assert!(lefts.len() == 1, "one column: {lefts:?}");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// Enter applies with nothing focused, but on a focused control it is that
    /// control's click: tabbed onto the card's first control, Enter applies
    /// nothing.
    /// flip: `ui::card_enter` answering every Enter and the `Act::None` guard
    /// dropped → fails at "applies nothing"; either alone holds for the focused
    /// close button this reaches.
    #[test]
    fn enter_on_a_focused_control_does_not_apply() {
        let (ctx, mut app) = app();
        let path = temp_file("enter", FILE);
        let canvas = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(1200.0, 760.0));
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1320.0, 820.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| app.tokens_import_ui(ui.ctx(), canvas));
        };
        app.open_tokens_import(path.clone(), false);
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        frame(&mut app, vec![key(egui::Key::Tab)]);
        frame(&mut app, vec![]);
        assert!(
            ctx.memory(|m| m.focused()).is_some(),
            "Tab reached a control"
        );
        frame(&mut app, vec![key(egui::Key::Enter)]);
        assert!(app.session.doc.variables().is_empty(), "applies nothing");

        // The control: with nothing focused, Enter applies.
        app.modals.tokens_import = None;
        ctx.memory_mut(|m| m.surrender_focus(m.focused().unwrap_or(egui::Id::NULL)));
        app.open_tokens_import(path.clone(), false);
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        assert!(ctx.memory(|m| m.focused()).is_none());
        frame(&mut app, vec![key(egui::Key::Enter)]);
        assert!(!app.session.doc.variables().is_empty(), "Enter applies");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// A long review opened after a short one takes its height on the first frame
    /// it is laid out, not a step a frame, and stands centred.
    /// flip: `list` in a scroll area that asks no least height → fails at "at once".
    #[test]
    fn a_long_review_opens_at_its_height_after_a_short_one() {
        let (ctx, mut app) = app();
        let many: Vec<String> = (0..40)
            .map(|i| format!(r##""{i}": {{ "$type": "color", "$value": "#6d8cd9" }}"##))
            .collect();
        let long = temp_file("long", &format!("{{ {} }}", many.join(",")));
        let short = temp_file("short", FILE);
        let canvas = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(1200.0, 760.0));
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1320.0, 820.0));
        let mut heights = |path: &PathBuf| {
            app.open_tokens_import(path.clone(), false);
            let heights = [(); 12].map(|()| {
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let _ = ctx.run_ui(input, |ui| app.tokens_import_ui(ui.ctx(), canvas));
                let card = ctx.memory(|m| m.area_rect(egui::Id::unique("tokens-import")));
                card.expect("the card is shown")
            });
            app.modals.tokens_import = None;
            let _ = ctx.run_ui(Default::default(), |_| {});
            let _ = ctx.run_ui(Default::default(), |_| {});
            heights
        };
        let before = heights(&short)[11];
        let after = heights(&long);
        let last = after[11];
        assert!(last.height() > before.height() + 100.0, "the fixture");
        // The first may be the pass that measures.
        assert!(
            (after[1].height() - last.height()).abs() < 1.0,
            "at once: {after:?}"
        );
        assert!(
            (last.center().y - screen.center().y).abs() < 1.0,
            "centred: {last:?}"
        );
        for path in [long, short] {
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
    }

    /// `Tab` walks the footer the way it reads: the link box, Cancel, then Apply.
    /// flip: `foot` (or `ui::footer_row_noted`) laying its buttons in a
    /// `right_to_left` row → fails at "left to right".
    #[test]
    fn tab_walks_the_footer_left_to_right() {
        let (ctx, mut app) = app();
        let path = temp_file("tab", FILE);
        app.open_tokens_import(path.clone(), false);
        let mut t = app.modals.tokens_import.take().expect("opened");
        assert!(t.linkable, "the box is drawn");
        let frame = |t: &mut TokensImport, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1320.0, 820.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let _ = foot(ui, t);
            });
            ctx.memory(|m| m.focused())
                .and_then(|id| ctx.read_response(id))
                .map(|r| r.rect)
        };
        let tab = || {
            vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        frame(&mut t, vec![]);
        let mut stops = Vec::new();
        for _ in 0..3 {
            frame(&mut t, tab());
            stops.push(frame(&mut t, vec![]).expect("a footer control holds the focus"));
        }
        assert!(
            stops.windows(2).all(|w| w[0].center().x < w[1].center().x),
            "left to right: {stops:?}"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// A click on a group's header closes that group and a second opens it;
    /// Alt-click closes every group.
    /// flip: `group_head` sensing hover only → fails at "the click closes it".
    #[test]
    fn a_group_header_click_closes_and_opens_it() {
        let (ctx, mut app) = app();
        let path = temp_file("collapse", FILE);
        app.open_tokens_import(path.clone(), false);
        let canvas = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(1200.0, 760.0));
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>, modifiers| {
            let input = crate::input::with_modifiers(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1320.0, 820.0),
                    )),
                    events,
                    ..Default::default()
                },
                modifiers,
            );
            let _ = ctx.run_ui(input, |ui| app.tokens_import_ui(ui.ctx(), canvas));
        };
        let none = egui::Modifiers::NONE;
        for _ in 0..3 {
            frame(&mut app, vec![], none);
        }
        let boxed = ctx
            .memory(|m| m.area_rect(egui::Id::unique("tokens-import")))
            .expect("the box is laid out");
        // Under the title, the chips, a divider and the column header.
        let at = egui::pos2(
            boxed.left() + 120.0,
            boxed.top() + 40.0 + 34.0 + 1.0 + 28.0 + 12.0,
        );
        let groups: HashSet<String> = {
            let t = app.modals.tokens_import.as_ref().unwrap();
            t.review
                .rows
                .iter()
                .map(|r| r.group.clone())
                .filter(|g| !g.is_empty())
                .collect()
        };
        assert!(groups.len() >= 2, "the fixture has groups: {groups:?}");
        let first = {
            let t = app.modals.tokens_import.as_ref().unwrap();
            t.review
                .rows
                .iter()
                .map(|r| &r.group)
                .find(|g| !g.is_empty())
                .unwrap()
                .clone()
        };
        let click = |app: &mut MastikApp, modifiers: egui::Modifiers| {
            frame(app, vec![egui::Event::PointerMoved(at)], modifiers);
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            };
            frame(app, vec![button(true)], modifiers);
            frame(app, vec![button(false)], modifiers);
            for _ in 0..40 {
                frame(app, vec![], none);
            }
        };
        let collapsed =
            |app: &MastikApp| app.modals.tokens_import.as_ref().unwrap().collapsed.clone();
        click(&mut app, none);
        assert_eq!(
            collapsed(&app),
            HashSet::from([first.clone()]),
            "the click closes it"
        );
        click(&mut app, none);
        assert!(collapsed(&app).is_empty(), "a second click opens it");
        click(&mut app, egui::Modifiers::ALT);
        assert_eq!(collapsed(&app), groups, "Alt-click closes every group");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// A `.json` dropped on the window opens the review; a browser's drop, which
    /// has no path, cannot be linked.
    #[test]
    fn a_dropped_json_opens_the_review() {
        let (ctx, mut app) = app();
        let input = egui::RawInput {
            dropped_files: vec![crate::import::drop_bytes("tokens.json", FILE.as_bytes())],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.take_dropped_images(ui.ctx()));
        let t = app
            .modals
            .tokens_import
            .as_ref()
            .expect("the review opened");
        assert!(!t.linkable && !t.link);
    }

    /// A UTF-16 tokens file dropped from a browser opens as it does from disk.
    /// flip: the bytes arm of `take_dropped_images` decoding as UTF-8 → fails at
    /// "the review opened".
    #[test]
    fn a_dropped_utf16_json_opens_the_review() {
        let (ctx, mut app) = app();
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(FILE.encode_utf16().flat_map(u16::to_le_bytes));
        let input = egui::RawInput {
            dropped_files: vec![crate::import::drop_bytes("tokens.json", bytes)],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.take_dropped_images(ui.ctx()));
        assert!(
            app.modals.tokens_import.is_some(),
            "the review opened: {:?}",
            app.session.status().text
        );
    }

    /// A file that is not tokens is refused on the status line, and nothing opens.
    #[test]
    fn a_file_that_is_not_tokens_is_refused() {
        let (_ctx, mut app) = app();
        let path = temp_file("refuse", "{ \"a\": 1 }");
        app.open_tokens_import(path.clone(), false);
        assert!(app.modals.tokens_import.is_none());
        assert_eq!(
            app.session.status().text,
            "“tokens.json” is not design tokens: a: a group or token must be an object"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
