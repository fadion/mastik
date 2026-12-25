//! Copy, cut and paste: the in-app clipboard and its system-clipboard receipt, guides
//! on the clipboard, *Copy as* SVG, CSS and PNG, and every paste door.

use super::*;

/// How far a pasted or duplicated **guide** sits from its original, along its one axis,
/// so repeated Ctrl+D lays out evenly spaced guides. Fixed, not the layers' Settings
/// offset: that may be 0, and a guide pasted onto itself would be invisible.
const GUIDE_PASTE_OFFSET: f64 = crate::prefs::CanvasPrefs::PASTE_DEFAULT as f64;

// A copy landing on its original would be invisible; checked at compile time.
const _: () = assert!(GUIDE_PASTE_OFFSET > 0.0);

/// The in-app clipboards on [`MastikApp`]: the layers, guides and appearance a copy
/// holds, and the receipt that says whether the system clipboard still matches.
#[derive(Default)]
pub(crate) struct ClipState {
    /// What a layer copy is holding: the subtrees, and the pictures they need.
    pub(crate) layers: Option<Clip>,
    /// The world box the copied layers occupied at copy time, which *Paste here*
    /// measures its offset from (after a cut there is nothing left to look up).
    pub(crate) from: Option<Rect>,
    /// What a cut that detached instances owes its first paste: a cut main moves.
    /// Set by [`MastikApp::cut_selection`], taken by [`MastikApp::paste_cut_move`],
    /// stale once the clipboard is replaced.
    pub(crate) cut_move: Option<CutMove>,
    /// A digest of the stand-in text the last in-app copy put on the system clipboard:
    /// the receipt [`MastikApp::owns_the_clipboard`] reads. A digest, since the stand-in
    /// can be megabytes.
    pub(crate) stamp: Option<ClipStamp>,
    /// The guides Ctrl+C put on the clipboard. Mutually exclusive with
    /// [`Self::layers`] by hand (every copy clears the other). The id is re-minted on paste.
    pub(crate) guides: Option<Vec<Guide>>,
    /// The appearance *Copy properties* (`Ctrl+Alt+C`) lifted off a layer. Not exclusive
    /// with the layer clipboard (`Ctrl+V` pastes, `Ctrl+Alt+V` paints); never reaches the
    /// system clipboard.
    pub(crate) properties: Option<mastik_core::build::Properties>,
}

/// How far *Paste here* moves the payload: enough to put `from`'s centre on the
/// pointer, or `fallback` (the paste offset) when there is no recorded box. Takes the
/// box, not the source ids, which are gone after a cut.
fn paste_aim(from: Option<Rect>, world: Point, fallback: Vec2) -> Vec2 {
    match from {
        Some(b) => world - b.center(),
        None => fallback,
    }
}

/// The guide a paste or a duplicate of `from` produces: a fresh id, the resolved
/// `owner`, and the original's position stepped along its own axis.
///
/// One rule for Ctrl+V and Ctrl+D. The scope is the caller's to resolve, since paste
/// must survive the original's frame being deleted. `step` is [`GUIDE_PASTE_OFFSET`],
/// or zero for paste in place.
fn pasted_guide(from: &Guide, id: GuideId, owner: NodeId, step: f64) -> Guide {
    Guide {
        id,
        owner,
        position: from.position + step,
        ..*from
    }
}

impl MastikApp {
    /// `Ctrl+V`'s whole decision: a picture, then the app's own payload, then text as a
    /// new layer. The layers win over text only while they are still what the OS
    /// clipboard describes ([`Self::owns_the_clipboard`]). [`Self::paste_at`] asks in
    /// the same order.
    pub(super) fn paste(&mut self) {
        if self.paste_image(None) {
            return;
        }
        match self.take_clipboard() {
            Clipboard::Layers
                if self.paste_into_selected_frame(self.paste_offset(), true)
                    || self.paste_clipboard() =>
            {
                return;
            }
            Clipboard::Unreadable => return,
            _ => {}
        }
        // Anything that is not markup is text.
        if self.paste_svg(None) {
            return;
        }
        self.paste_text_as_layer(None);
    }

    /// `Ctrl+Shift+V`: the clipboard back at the **coordinates it was copied from**
    /// (`docs/shortcuts.md` §7): a zero offset through [`Self::paste_clipboard_at`], in
    /// [`Self::paste`]'s payload order. A picture or markup has no position to restore.
    /// Guides are taken here with a zero step, since `paste_clipboard_at` would step them.
    pub(super) fn paste_in_place(&mut self) {
        if self.paste_image(None) {
            return;
        }
        match self.take_clipboard() {
            Clipboard::Layers => {
                if self.paste_guides(0.0) {
                    return;
                }
                if self.paste_into_selected_frame(Vec2::ZERO, false)
                    || self.paste_clipboard_at(Vec2::ZERO)
                {
                    return;
                }
            }
            Clipboard::Unreadable => return,
            Clipboard::Foreign => {}
        }
        // Markup has no "in place" to restore, as a picture does not.
        if self.paste_svg(None) {
            return;
        }
        self.paste_text_as_layer(None);
    }

    /// Whether the in-app clipboard still holds what the **system** clipboard describes.
    ///
    /// Every in-app copy puts a text stand-in on the system clipboard, doubling as a
    /// receipt: if the clipboard no longer reads back as it, something else has copied
    /// since. "No stamp" means nothing of ours is on it ([`Self::stamp_clipboard`]).
    /// Takes the text, so callers read the OS clipboard once.
    pub(crate) fn owns_the_clipboard(&self, text: Option<&str>) -> bool {
        let Some(stamp) = self.clipboard.stamp else {
            debug_assert!(
                self.clipboard.layers.is_none() && self.clipboard.guides.is_none(),
                "a clipboard payload was set without its stamp"
            );
            return false;
        };
        text.is_some_and(|t| ClipStamp::of(t) == stamp)
    }

    /// What the clipboard is holding for the layer arm, adopting a copy made in another
    /// `mastik` window on the way past. Every paste door calls this. The receipt is a
    /// fast path; adopting rather than pasting keeps placement in
    /// [`Self::paste_clipboard_at`], whose fallback to the canvas root handles a foreign
    /// copy's unknown parent. One OS read per call.
    pub(super) fn take_clipboard(&mut self) -> Clipboard {
        let Some(text) = system_clipboard_text() else {
            return Clipboard::Foreign;
        };
        if self.owns_the_clipboard(Some(&text)) {
            return Clipboard::Layers;
        }
        self.adopt_clip_text(text)
    }

    /// [`Self::take_clipboard`]'s decision with the OS read lifted off, so a test can
    /// hand it the text a real [`Self::copy_selection`] produced.
    pub(super) fn adopt_clip_text(&mut self, text: String) -> Clipboard {
        let Some(read) = mastik_core::io::clip::read(&text) else {
            return Clipboard::Foreign;
        };
        let payload = match read {
            Ok(payload) => payload,
            Err(e) => {
                self.session.fail(match &e {
                    mastik_core::io::IoError::UnsupportedVersion(v) => {
                        format!("That copy came from a build this one cannot read (schema {v})")
                    }
                    mastik_core::io::IoError::Integrity(what) => {
                        format!("That copy is not one this build can use ({what})")
                    }
                    mastik_core::io::IoError::Serde(_)
                    | mastik_core::io::IoError::WouldNotReopen(_) => {
                        format!("That copy is damaged and could not be read ({e})")
                    }
                });
                return Clipboard::Unreadable;
            }
        };
        self.clipboard.from = payload.from;
        self.clipboard.layers = Some(Clip {
            subtrees: payload.subtrees,
            baked: payload.baked,
            baked_brushes: Vec::new(),
            kits: payload.kits,
            images: payload.images,
            vars: payload.vars,
        });
        // So a second paste of the same foreign copy takes the fast path.
        self.clipboard.stamp = Some(ClipStamp::of(&text));
        // One clipboard, two typed fields — see `ClipState::guides`.
        self.clipboard.guides = None;
        Clipboard::Layers
    }

    /// Put `text` on the system clipboard **and** keep it as the receipt
    /// [`Self::owns_the_clipboard`] reads back, so no copy site can forget the stamp.
    pub(super) fn stamp_clipboard(&mut self, ctx: &egui::Context, text: String) {
        self.clipboard.stamp = Some(ClipStamp::of(&text));
        ctx.copy_text(text);
    }

    /// The clipboard as a paste into this document takes it: a subtree whose
    /// live brush is neither copied nor here pastes as its baked twin
    /// (`live_brush::fitted`), the brushes it bakes named for the sentence.
    pub(super) fn clip_here(&self) -> Option<Clip> {
        let mut clip = self.clipboard.layers.clone()?;
        if !clip.baked.is_empty() {
            let (subtrees, names) =
                mastik_core::live_brush::fitted(&self.session.doc, &clip.subtrees, &clip.baked);
            clip.subtrees = subtrees;
            clip.baked_brushes = names;
        }
        Some(clip)
    }

    /// Copy the selection into the in-app clipboard, and put a text stand-in on the
    /// **system** clipboard: `egui_winit` emits `Event::Paste`, Ctrl+V's only form, only
    /// for a non-empty clipboard. The layer names on the first line, then the payload past
    /// `mastik_core::io::clip::FENCE`, so Mastik pastes layers from the system
    /// clipboard too: after a relaunch, or from another build or machine.
    ///
    /// Returns that text, or `None` for a guide copy or nothing copied; only tests
    /// modelling a paste from outside read it.
    pub(super) fn copy_selection(&mut self, ctx: &egui::Context) -> Option<String> {
        // Guides are never selected alongside layers.
        if self.copy_guides(ctx) {
            return None;
        }
        // Outermost only: copying a group and its child would paste the child twice.
        let ids = build::outermost(&self.session.doc, self.session.selection.ids());
        let names: Vec<String> = ids
            .iter()
            .filter_map(|id| self.session.doc.get(*id))
            .map(|n| n.name().to_string())
            .collect();
        let templates: Vec<Vec<Node>> = ids
            .iter()
            .filter_map(|id| self.session.doc.capture_subtree(*id))
            .collect();
        if templates.is_empty() {
            return None;
        }
        // Taken while the originals still exist: `cut_selection` deletes next.
        self.clipboard.from = ids
            .iter()
            .filter_map(|id| self.session.preview_world_bounds(*id))
            .reduce(|a, b| a.union(b));
        // Kit mains and image entries (`Clip`), taken while their document is on screen.
        let kits = mastik_core::kit::carried(&self.session.doc, &templates);
        let flat: Vec<Node> = templates.iter().chain(&kits).flatten().cloned().collect();
        let images: Vec<_> = build::image_ids_in(&flat)
            .into_iter()
            .filter_map(|id| Some((id.clone(), self.session.doc.image(&id)?.clone())))
            .collect();
        // Only this document can say what a binding draws.
        let vars = mastik_core::variable::carried_with_kits(&self.session.doc, &templates, &kits);
        // Nor what a live brush left behind draws. Minted from a copy of the
        // counter: a paste mints its own ids.
        let mut minter = mastik_core::IdSource::new(self.session.ids.actor());
        minter.skip_to(self.session.ids.next_seq());
        let baked = mastik_core::live_brush::baked_copies(
            &self.session.doc,
            &self.session.resolved,
            &ids,
            &mut minter,
        );
        // The names alone if `write` fails: only the cross-window paste is lost.
        let heading = names.join(", ");
        let text = mastik_core::io::clip::write_baking(
            &templates,
            &baked,
            &kits,
            &images,
            &vars,
            self.clipboard.from,
            &heading,
        )
        .unwrap_or(heading);
        self.stamp_clipboard(ctx, text.clone());
        self.session.info(format!(
            "Copied {}",
            crate::ui::count(templates.len(), "layer")
        ));
        self.clipboard.layers = Some(Clip {
            subtrees: templates,
            baked,
            baked_brushes: Vec::new(),
            kits,
            images,
            vars,
        });
        // One clipboard, two typed fields — see `ClipState::guides`.
        self.clipboard.guides = None;
        Some(text)
    }

    /// Copy the selected guides; returns whether there were any. The system clipboard
    /// gets a stand-in of each guide's axis and number.
    pub(super) fn copy_guides(&mut self, ctx: &egui::Context) -> bool {
        let guides: Vec<Guide> = self
            .session
            .selection
            .guides()
            .iter()
            .filter_map(|id| self.session.doc.guide(*id))
            .copied()
            .collect();
        if guides.is_empty() {
            return false;
        }
        let text: Vec<String> = guides
            .iter()
            .map(|g| format!("{} {}", g.axis.position_label(), g.position))
            .collect();
        self.stamp_clipboard(ctx, text.join(", "));
        self.session.info(format!(
            "Copied {}",
            crate::ui::count(guides.len(), "guide")
        ));
        self.clipboard.guides = Some(guides);
        self.clipboard.layers = None;
        // Cleared with the payload it belongs to.
        self.clipboard.from = None;
        true
    }

    /// Paste the copied guides, each **into the scope its original had**, offset along
    /// its own axis. Returns whether there was anything to paste. A canvas-wide guide
    /// lands on the current page; a guide whose frame has since been deleted, or is on
    /// another page, falls back to the current page's canvas rather than being dropped.
    pub(super) fn paste_guides(&mut self, step: f64) -> bool {
        let Some(guides) = self.clipboard.guides.clone() else {
            return false;
        };
        let page = self.session.page;
        let mut ops = Vec::new();
        let mut ids = Vec::new();
        let mut orphaned = 0;
        for guide in guides {
            let doc = &self.session.doc;
            let framed = !doc.is_page(guide.owner);
            let owner = if framed && doc.page_of(guide.owner) == Some(page) {
                guide.owner
            } else {
                page
            };
            if framed && owner == page {
                orphaned += 1;
            }
            let id = GuideId(self.session.ids.mint());
            ids.push(id);
            ops.push(Operation::AddGuide {
                guide: pasted_guide(&guide, id, owner, step),
            });
        }
        // Counted off the paste, not the selection, which locked guides leave alone.
        let n = ids.len();
        if ops.is_empty() || !self.session.commit(Transaction(ops)) {
            return true;
        }
        self.select_pasted_guides(ids);
        self.session.info(match orphaned {
            0 => format!("Pasted {}", crate::ui::count(n, "guide")),
            orphaned => format!(
                "Pasted {} — {orphaned} whose frame is gone are now on the canvas",
                crate::ui::count(n, "guide")
            ),
        });
        true
    }

    /// Ctrl+D on guides: a copy of each selected guide, in its own scope, offset along its
    /// axis. Returns whether there were any. Not routed through the clipboard, which
    /// Ctrl+D must not overwrite.
    pub(super) fn duplicate_guides(&mut self) -> bool {
        let guides: Vec<Guide> = self
            .session
            .selection
            .guides()
            .iter()
            .filter_map(|id| self.session.doc.guide(*id))
            .copied()
            .collect();
        if guides.is_empty() {
            return false;
        }
        let mut ops = Vec::new();
        let mut ids = Vec::new();
        for guide in guides {
            let id = GuideId(self.session.ids.mint());
            ids.push(id);
            ops.push(Operation::AddGuide {
                guide: pasted_guide(&guide, id, guide.owner, GUIDE_PASTE_OFFSET),
            });
        }
        let n = ops.len();
        if self.session.commit(Transaction(ops)) {
            self.select_pasted_guides(ids);
            self.session
                .info(format!("Duplicated {}", crate::ui::count(n, "guide")));
        }
        true
    }

    /// Make `ids` the selection, honouring the guide lock: locked guides are
    /// unselectable (`MastikApp::guide_at`), so a fresh copy is not selected.
    pub(super) fn select_pasted_guides(&mut self, ids: Vec<GuideId>) {
        if self.switches.lock_guides {
            return;
        }
        self.session.selection.clear();
        for id in ids {
            self.session.selection.toggle_guide(id);
        }
    }

    /// Cut is copy then delete, and one undo step. Nothing selected leaves the clipboard
    /// alone.
    ///
    /// A cut main moves: its delete detaches the instances, the cut remembers each link
    /// it took ([`ClipState::cut_move`]), and the first paste in this document restores the
    /// main under its own ids and relinks them ([`Self::paste_cut_move`]).
    pub(super) fn cut_selection(&mut self, ctx: &egui::Context) {
        let layers = !build::outermost(&self.session.doc, self.session.selection.ids()).is_empty();
        let guides = !self.session.selection.guides().is_empty();
        if !layers && !guides {
            return;
        }
        self.copy_selection(ctx);
        if guides {
            // A refused removal keeps its own reason on the status line.
            if self.remove_selected_guides() {
                self.session.info("Cut");
            }
            return;
        }
        self.clipboard.cut_move = None;
        // A pattern fill tiling a cut layer names it by id, so a paste restores
        // it under its own ids, as it does a main's instances.
        let tiled = {
            let doc = &self.session.doc;
            let cut = build::outermost(doc, self.session.selection.ids());
            mastik_core::pattern::orphaned(doc, &cut)
        };
        let Some(d) = self.delete_layers() else {
            return;
        };
        if !d.links.is_empty() || tiled > 0 {
            self.clipboard.cut_move = Some(CutMove {
                doc_page: self.session.page,
                roots: self
                    .clipboard
                    .layers
                    .iter()
                    .flat_map(|c| &c.subtrees)
                    .filter_map(|s| s.first().map(|n| n.id()))
                    .collect(),
                links: d.links,
                stamp: self.clipboard.stamp,
                depth: self.session.history.undo_depth(),
                parked: None,
            });
        }
        self.session.info(match (d.detached, d.name) {
            (0, _) => "Cut".to_string(),
            (n, Some(name)) => format!(
                "Cut “{name}” — {} will follow it on paste",
                crate::ui::count(n, "instance")
            ),
            (n, None) => format!(
                "Cut {} — {} will follow on paste",
                crate::ui::count(d.count, "layer"),
                crate::ui::count(n, "instance")
            ),
        });
    }

    /// Put the selection on the system clipboard as an SVG document, from the committed
    /// document so a gesture in flight cannot leak into it.
    ///
    /// `build::in_document_order` drops children of selected groups and restores z-order
    /// (`Selection::ids` is pick order). No [`ClipState::stamp`]: `owns_the_clipboard`
    /// must answer no afterwards.
    pub(crate) fn copy_as_svg(&mut self, ctx: &egui::Context) {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        // The reported form: the status line is the only place to say the markup is not
        // quite the document.
        let (out, n) = match copy_subject(doc, res, self.session.selection.ids()) {
            CopySubject::Nothing => return,
            CopySubject::Region(view, origins) => (
                mastik_export::svg::svg_region(
                    doc,
                    res,
                    &origins,
                    view,
                    mastik_core::ExportText::Live,
                ),
                1,
            ),
            CopySubject::Layers(ids) => (
                mastik_export::svg::svg_of_reported(doc, res, &ids),
                ids.len(),
            ),
        };
        let note = crate::panels::fidelity_clauses(&out.approximated, &out.round_trip);
        ctx.copy_text(out.svg);
        self.session.info(match note {
            None => format!("Copied {} as SVG", crate::ui::count(n, "layer")),
            Some(note) => format!("Copied {} as SVG — {note}", crate::ui::count(n, "layer")),
        });
    }

    /// Put each selected layer's CSS on the clipboard as text, under a comment
    /// naming it: a leaf's declarations, a container's rules for its subtree
    /// (`mastik_export::code::css_of`).
    pub(crate) fn copy_as_css(&mut self, ctx: &egui::Context) {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let ids = match copy_subject(doc, res, self.session.selection.ids()) {
            CopySubject::Nothing => return,
            CopySubject::Region(..) => {
                self.session
                    .info("A slice has no CSS: it is a region, not a layer");
                return;
            }
            CopySubject::Layers(ids) => ids,
        };
        let css = mastik_export::code::css_of(&self.session.doc, &self.session.resolved, &ids);
        ctx.copy_text(css);
        self.session.info(format!(
            "Copied {} as CSS",
            crate::ui::count(ids.len(), "layer")
        ));
    }

    /// *Copy as PNG* — the selection as a picture on the clipboard at `scale`×,
    /// transparent, rendered on a worker from a copy of the committed document;
    /// [`Self::poll_png_copy`] hands it to the clipboard. A second copy replaces
    /// one still rendering.
    ///
    /// `raster_of`, not `png_of`: `arboard::ImageData` takes raw RGBA, and encoded PNG
    /// bytes would paste as noise. Ordered as in [`Self::copy_as_svg`]. No
    /// `clipboard_stamp`: it would make `owns_the_clipboard` answer yes for a flat picture.
    pub(crate) fn copy_as_png(&mut self, scale: u8) {
        let subject = copy_subject(
            &self.session.doc,
            &self.session.resolved,
            self.session.selection.ids(),
        );
        let n = match &subject {
            CopySubject::Nothing => return,
            CopySubject::Region(..) => 1,
            CopySubject::Layers(ids) => ids.len(),
        };
        // `arboard` directly, since egui's clipboard is text-only; refused on a headless app.
        if !clipboard_is_reachable() {
            self.session
                .info("Copying to the clipboard is off in this build".to_string());
            return;
        }
        let (doc, resolved) = (self.session.doc.clone(), self.session.resolved.clone());
        let job = crate::infra::job::Job::spawn("mastik-copy-png", &self.egui_ctx, move || {
            Self::png_for_the_clipboard(&doc, &resolved, &subject, scale)
        });
        self.png_copy = Some((job, n));
        self.session.info("Copying as PNG…");
    }

    /// Put *Copy as PNG*'s picture on the clipboard once its render lands — unless
    /// something was copied since, which the picture would overwrite.
    pub(super) fn poll_png_copy(&mut self, ctx: &egui::Context) {
        let Some((job, _)) = &self.png_copy else {
            return;
        };
        let copied = ctx.output(|o| {
            o.commands
                .iter()
                .any(|c| matches!(c, egui::OutputCommand::CopyText(_)))
        });
        if copied {
            self.png_copy = None;
            return;
        }
        let raster = match job.poll() {
            Ok(None) => return,
            Ok(Some(raster)) => raster,
            Err(()) => None,
        };
        let Some((_, n)) = self.png_copy.take() else {
            return;
        };
        let Some(raster) = raster else {
            self.session.info("Nothing to copy as PNG");
            return;
        };
        let (w, h) = (raster.width, raster.height);
        let image = arboard::ImageData {
            width: w as usize,
            height: h as usize,
            bytes: raster.rgba.into(),
        };
        let wrote = with_clipboard(|c| c.set_image(image))
            .unwrap_or(Err(arboard::Error::ClipboardNotSupported));
        match wrote {
            Ok(()) => self.session.info(format!(
                "Copied {} as PNG, {w}×{h}",
                crate::ui::count(n, "layer")
            )),
            Err(e) => self
                .session
                .info(format!("Could not copy the picture: {e}")),
        }
    }

    /// The picture *Copy as PNG* hands the clipboard: raw RGBA at `scale` device
    /// pixels per world unit. Takes no `self`, so it is testable without the OS
    /// clipboard.
    pub(super) fn png_for_the_clipboard(
        doc: &mastik_core::Document,
        res: &mastik_core::Resolved,
        subject: &CopySubject,
        scale: u8,
    ) -> Option<mastik_export::png::Raster> {
        let opts = mastik_export::png::RasterOpts {
            scale: f64::from(scale.max(1)),
            ..Default::default()
        };
        match subject {
            CopySubject::Nothing => None,
            CopySubject::Region(view, origins) => Some(mastik_export::png::raster_region(
                doc, res, origins, *view, &opts,
            )),
            CopySubject::Layers(ids) => mastik_export::png::raster_of(doc, res, ids, &opts),
        }
    }

    /// The layer *Copy properties* would lift an appearance off: the key layer, else a
    /// lone selected layer. `None` for an unkeyed multi-selection and for a layer with no
    /// appearance, such as a group.
    pub(crate) fn properties_source(&self) -> Option<(NodeId, build::Properties)> {
        let sel = &self.session.selection;
        let id = sel.key().or_else(|| sel.single())?;
        let props = build::properties_of(&self.session.doc, id)?;
        Some((id, props))
    }

    /// Lift the source layer's fills, strokes, effects and opacity into
    /// [`ClipState::properties`] (`Ctrl`+`Alt`+`C`). Reads the committed node, not a
    /// gesture's preview.
    pub(super) fn copy_properties(&mut self) {
        let Some((_, props)) = self.properties_source() else {
            return;
        };
        let mut parts: Vec<&str> = [
            (!props.fills.is_empty()).then_some("fill"),
            (!props.strokes.is_empty()).then_some("stroke"),
            (!props.effects.is_empty()).then_some("effects"),
        ]
        .into_iter()
        .flatten()
        .collect();
        parts.push("opacity");
        let what = match parts.split_last() {
            Some((last, [])) => last.to_string(),
            Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
            None => unreachable!("opacity is always copied"),
        };
        self.clipboard.properties = Some(props);
        self.session.info(format!("Copied {what}"));
    }

    /// Give the selection the appearance the clipboard is holding (`Ctrl`+`Alt`+`V`,
    /// `build::paste_properties`). One undo step; an empty transaction says so.
    pub(super) fn paste_properties(&mut self) {
        let Some(props) = self.clipboard.properties.clone() else {
            return;
        };
        let ids = self.session.selection.ids().to_vec();
        let tx = build::paste_properties(&self.session.doc, &ids, &props, &mut self.session.ids);
        if tx.0.is_empty() {
            self.session.info("Already has these properties");
            return;
        }
        // Layers actually changed (one layer can take several ops, hence the dedup).
        let mut touched: Vec<_> = tx.0.iter().filter_map(|op| op.overwrites()).collect();
        touched.sort_unstable();
        touched.dedup();
        let layers = touched.len();
        // Read before the commit, which cannot report either.
        let (rebound, mut cut) = properties_landing(&self.session.doc, &props);
        for name in paints_overwritten(&self.session.doc, &tx) {
            if !cut.contains(&name) {
                cut.push(name);
            }
        }
        if self.session.commit(tx) {
            let (styles, mut vars) = self.session.last_detached().clone();
            for name in cut {
                if !vars.contains(&name) {
                    vars.push(name);
                }
            }
            vars.sort();
            let mut said = match layers {
                1 => "Pasted properties".to_owned(),
                n => format!("Pasted properties onto {n} layers"),
            };
            match rebound.as_slice() {
                [] => {}
                [one] => said.push_str(&format!(" · Rebound {one}")),
                many => said.push_str(&format!(" · Rebound {} variables", many.len())),
            }
            if let Some(detached) = crate::session::said_detached(styles, vars) {
                said.push_str(&format!(" · {detached}"));
            }
            self.session.info(said);
        }
    }

    /// Returns whether it took the paste, so [`Self::paste`] can fall through to text.
    pub(super) fn paste_clipboard(&mut self) -> bool {
        self.paste_clipboard_at(self.paste_offset())
    }

    /// How far a pasted copy sits from its original, in its parent's space: Settings ▸
    /// Canvas ▸ *Paste offset*, on both axes.
    pub(crate) fn paste_offset(&self) -> Vec2 {
        let d = self.prefs.canvas.paste_offset();
        Vec2::new(d, d)
    }

    /// [`Self::paste_clipboard`] with the placement offset spelled out (*Paste here*).
    pub(super) fn paste_clipboard_at(&mut self, offset: Vec2) -> bool {
        // The guide step is the constant, not `offset`; *Paste in place* takes the guide
        // arm itself.
        if self.paste_guides(GUIDE_PASTE_OFFSET) {
            return true;
        }
        let Some(clip) = self.clip_here() else {
            return false;
        };
        let templates = &clip.subtrees;
        let fallback = self.session.page;
        let mut placements = Vec::new();
        for template in templates {
            // Back where it came from if that parent is still on this page, else this
            // page's canvas: a paste never lands on a page out of sight.
            let parent = template
                .first()
                .and_then(|n| n.parent())
                .filter(|p| self.session.doc.page_of(*p) == Some(fallback))
                .unwrap_or(fallback);
            // Just above the original (the template still carries its id); appended
            // when the original is gone.
            let from = template.first().map(|n| n.id());
            let index = from
                .filter(|id| self.session.doc.get(*id).and_then(|n| n.parent()) == Some(parent))
                .and_then(|id| {
                    self.session
                        .doc
                        .get(parent)?
                        .children()
                        .iter()
                        .position(|c| *c == id)
                })
                .map(|i| i + 1);
            placements.push(build::Placement {
                // Rebound for this document, or detached where it has no such variable.
                nodes: mastik_core::variable::land(&self.session.doc, &clip.vars, template.clone()),
                parent,
                index,
            });
        }
        self.insert_all(
            placements,
            "Pasted",
            offset,
            &clip.images,
            &clip.kits,
            &clip.vars.tokens,
            &clip.baked_brushes,
        );
        true
    }

    /// Where a clipboard template drew, in world space: its original's placement while
    /// that is still in the document, else its stored transform under its old parent
    /// (the canvas for a parent that is gone or foreign, as [`Self::paste_clipboard_at`]
    /// falls back).
    fn template_world(&self, template: &[Node]) -> Option<mastik_core::kurbo::Affine> {
        let root = template.first()?;
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        if doc.contains(root.id())
            && let Some(world) = res.world_transform(root.id())
        {
            return Some(world);
        }
        let parent = root
            .parent()
            .filter(|p| doc.contains(*p))
            .and_then(|p| res.world_transform(p))
            .unwrap_or(mastik_core::kurbo::Affine::IDENTITY);
        Some(parent * root.transform())
    }

    /// The box the clipboard's layers occupy where [`Self::template_world`] places them:
    /// their originals' boxes now, while every one is still in the document, else the
    /// box recorded at the copy. A copy-time box alone would aim off by however far an
    /// original moved since.
    fn clip_box(&self, clip: &Clip) -> Option<Rect> {
        let now: Option<Vec<Rect>> = clip
            .subtrees
            .iter()
            .map(|t| {
                let id = t.first()?.id();
                self.session.doc.contains(id).then_some(())?;
                self.session.resolved.world_bounds(id)
            })
            .collect();
        match now {
            Some(boxes) if !boxes.is_empty() => boxes.into_iter().reduce(|a, b| a.union(b)),
            _ => self.clipboard.from,
        }
    }

    /// `templates`, landed for this document, each root re-placed under `parent` at
    /// where it drew moved by `shift` (world space), at `index` of each.
    fn rebased_placements(
        &self,
        clip: &Clip,
        parent: NodeId,
        shift: Vec2,
        index: impl Fn(&[Node]) -> Option<usize>,
    ) -> Vec<build::Placement> {
        let Some(parent_world) = self.session.resolved.world_transform(parent) else {
            return Vec::new();
        };
        clip.subtrees
            .iter()
            .filter_map(|template| {
                let root = template.first()?.id();
                let world = self.template_world(template)?;
                let local =
                    parent_world.inverse() * mastik_core::kurbo::Affine::translate(shift) * world;
                let mut nodes =
                    mastik_core::variable::land(&self.session.doc, &clip.vars, template.clone());
                let landed = nodes.iter_mut().find(|n| n.id() == root)?;
                *landed = landed.with_transform(local);
                Some(build::Placement {
                    nodes,
                    parent,
                    index: index(template),
                })
            })
            .collect()
    }

    /// `Ctrl+V` and `Ctrl+Shift+V` with one frame selected: the clipboard goes inside
    /// it, on top. Pasted layers that would overlap the frame keep their place,
    /// `offset` from it; with `centre`, layers that would land outside it are centred
    /// on it instead.
    ///
    /// `false` leaves the ordinary paste to run: no layers on the clipboard, no lone
    /// unlocked frame, a clipboard holding that frame or what holds it (a duplicate,
    /// not a nesting), every layer copied from inside it already, or a paste the
    /// component rules refuse there.
    pub(super) fn paste_into_selected_frame(&mut self, offset: Vec2, centre: bool) -> bool {
        let Some(clip) = self.clip_here() else {
            return false;
        };
        let doc = &self.session.doc;
        let Some(frame) = self.session.selection.single() else {
            return false;
        };
        if !matches!(
            doc.get(frame).map(|n| n.kind()),
            Some(NodeKind::Artboard { .. })
        ) || mastik_core::query::is_effectively_locked(doc, frame)
            || is_chart(doc, frame)
            || mastik_core::query::is_icon_frame(doc, frame)
        {
            return false;
        }
        let roots: Vec<NodeId> = clip
            .subtrees
            .iter()
            .filter_map(|t| t.first().map(|n| n.id()))
            .collect();
        let holds_frame = doc.self_and_ancestors(frame).any(|c| roots.contains(&c));
        let from_inside = clip
            .subtrees
            .iter()
            .all(|t| t.first().and_then(|n| n.parent()) == Some(frame));
        if holds_frame || from_inside {
            return false;
        }
        let Some(frame_box) = self.session.resolved.world_bounds(frame) else {
            return false;
        };
        let shift = match self.clip_box(&clip) {
            Some(from) if centre && !(from + offset).overlaps(frame_box) => {
                frame_box.center() - from.center()
            }
            _ => offset,
        };
        let placements = self.rebased_placements(&clip, frame, shift, |template| {
            // A layer copied from this frame still lands above its original.
            let id = template.first()?.id();
            let siblings = self.session.doc.get(frame)?.children();
            siblings.iter().position(|c| *c == id).map(|i| i + 1)
        });
        if placements.is_empty()
            || !self.paste_is_held(&placements, &clip.images, &clip.kits, &clip.vars.tokens)
        {
            return false;
        }
        self.insert_all(
            placements,
            "Pasted",
            Vec2::ZERO,
            &clip.images,
            &clip.kits,
            &clip.vars.tokens,
            &clip.baked_brushes,
        );
        true
    }

    /// *Paste*, through the **layers panel's** door: the clipboard as a sibling
    /// immediately above the right-clicked row. Same payload order as [`Self::paste`];
    /// only layers take the row's slot.
    pub(crate) fn paste_beside(&mut self, id: NodeId) {
        if self.paste_image(None) {
            return;
        }
        match self.take_clipboard() {
            Clipboard::Layers if self.paste_clipboard_beside(id) => return,
            Clipboard::Unreadable => return,
            _ => {}
        }
        // Markup is vector layers here as at every other door.
        if self.paste_svg(None) {
            return;
        }
        self.paste_text_as_layer(None);
    }

    /// The layer half of [`Self::paste_beside`]; returns whether it took the paste. Falls
    /// back to the ordinary paste where "beside this row" has no answer (the root, or a
    /// row whose parent is gone).
    pub(super) fn paste_clipboard_beside(&mut self, id: NodeId) -> bool {
        // Guides have no place in the tree.
        if self.paste_guides(GUIDE_PASTE_OFFSET) {
            return true;
        }
        let Some(clip) = self.clip_here() else {
            return false;
        };
        let templates = &clip.subtrees;
        let offset = self.paste_offset();
        let Some((parent, above)) = crate::canvas::sibling_slot_above(&self.session.doc, id) else {
            return self.paste_clipboard_at(offset);
        };
        // Every template targets the one slot; `insert_subtrees` advances each past those
        // already inserted, so they keep their order.
        let placements: Vec<build::Placement> = templates
            .iter()
            .map(|template| build::Placement {
                nodes: mastik_core::variable::land(&self.session.doc, &clip.vars, template.clone()),
                parent,
                index: Some(above),
            })
            .collect();
        // Same fallback where the component rules refuse the slot (e.g. `m` pasted
        // inside main `m` would be a `ComponentCycle`).
        if !self.paste_is_held(&placements, &clip.images, &clip.kits, &clip.vars.tokens) {
            return self.paste_clipboard_at(offset);
        }
        // Offset like every other paste: this door decided the *slot*, not the position.
        self.insert_all(
            placements,
            "Pasted",
            offset,
            &clip.images,
            &clip.kits,
            &clip.vars.tokens,
            &clip.baked_brushes,
        );
        true
    }

    /// Whether the document would take `placements` as an ordinary paste, asked by
    /// [`Self::paste_clipboard_beside`], whose slot is the user's. Only the component
    /// rules can refuse, and only under a main or an instance; there the paste is built,
    /// settled as the commit would (`propagate::owed`) and applied to a clone.
    fn paste_is_held(
        &mut self,
        placements: &[build::Placement],
        images: &[(mastik_core::ImageId, mastik_core::ImageEntry)],
        kits: &[Vec<Node>],
        tokens: &mastik_core::kit_tokens::Tokens,
    ) -> bool {
        let doc = &self.session.doc;
        let under_a_component = placements.iter().any(|p| {
            doc.self_and_ancestors(p.parent)
                .filter_map(|a| doc.get(a))
                .any(|n| n.component() || n.link().is_some())
        });
        if !under_a_component {
            return true;
        }
        // The transaction `insert_all` will commit, kit mains included, or a carried instance
        // would be judged detached. A refused carry is `insert_all`'s to report.
        let offset = self.paste_offset();
        let doc = &self.session.doc;
        let Ok((tx, _)) = mastik_core::kit::insert_carrying(
            doc,
            &mut self.session.ids,
            kits,
            tokens,
            placements,
            offset,
        ) else {
            return true;
        };
        let mut ops = build::missing_image_ops(doc, images);
        ops.extend(tx.0);
        let mut tx = Transaction(ops);
        mastik_core::propagate::owed(doc, &mut tx, &mut self.session.ids);
        doc.clone().apply(&tx).is_ok()
    }

    /// *Paste here*: the clipboard, centred on `world`. The offset is measured from the
    /// bounds recorded in [`ClipState::from`], so a cut aims too. Payloads go in
    /// [`Self::paste`]'s order, each placed at the pointer.
    pub(crate) fn paste_at(&mut self, world: Point) {
        if self.paste_image(Some(world)) {
            return;
        }
        match self.take_clipboard() {
            // `clipboard_from` is read after the adoption: a foreign copy aims by its own box.
            Clipboard::Layers
                if self.paste_clipboard_at(paste_aim(
                    self.clipboard.from,
                    world,
                    self.paste_offset(),
                )) =>
            {
                return;
            }
            Clipboard::Unreadable => return,
            _ => {}
        }
        if self.paste_svg(Some(world)) {
            return;
        }
        self.paste_text_as_layer(Some(world));
    }

    /// Insert captured subtrees as one undo step, offset by `offset` in their parent's
    /// space, and select the results. `images` and `kits` are what nodes cannot carry
    /// themselves (image-table entries, vendored kit mains); only what this document is
    /// missing is added.
    /// `baked_brushes` names the brushes the paste baked, for its sentence.
    #[expect(clippy::too_many_arguments, reason = "each is a part of the clipboard")]
    pub(super) fn insert_all(
        &mut self,
        placements: Vec<build::Placement>,
        verb: &str,
        offset: Vec2,
        images: &[(mastik_core::ImageId, mastik_core::ImageEntry)],
        kits: &[Vec<Node>],
        tokens: &mastik_core::kit_tokens::Tokens,
        baked_brushes: &[String],
    ) {
        if placements.is_empty() {
            return;
        }
        if self.paste_cut_move(&placements, verb, offset, images) {
            return;
        }
        let (tx, created) = match mastik_core::kit::insert_carrying(
            &self.session.doc,
            &mut self.session.ids,
            kits,
            tokens,
            &placements,
            offset,
        ) {
            Ok(built) => built,
            Err(e) => {
                let why = self.carry_refused(&e);
                return self.session.fail(why);
            }
        };
        // Image entries first, so the undo removes them after the layers using them.
        let mut ops = build::missing_image_ops(&self.session.doc, images);
        ops.extend(tx.0);
        let tx = Transaction(ops);
        if self.session.commit(tx) && !created.is_empty() {
            let detached = landed_detached(&self.session.doc, &placements, &created);
            let mut said = format!("{verb} {}", crate::ui::count(created.len(), "layer"));
            if detached > 0 {
                said.push_str(&format!(
                    " · {} detached — {} not in this document",
                    crate::ui::count(detached, "instance"),
                    if detached == 1 {
                        "its main is"
                    } else {
                        "their mains are"
                    },
                ));
            }
            if let Some(note) = baked_note(baked_brushes) {
                said.push_str(&format!(" · {note}"));
            }
            self.session.info(said);
            self.session.selection.set(created);
        }
    }

    /// The paste that makes a cut a move: when `placements` are the clipboard a
    /// [`CutMove`] was taken for, in the document it was cut from, they go in under their
    /// own ids and every link the cut's delete took is given back. Taken once.
    ///
    /// `false` leaves the ordinary paste to run, including for a move the commit refuses.
    fn paste_cut_move(
        &mut self,
        placements: &[build::Placement],
        verb: &str,
        offset: Vec2,
        images: &[(mastik_core::ImageId, mastik_core::ImageEntry)],
    ) -> bool {
        let doc = &self.session.doc;
        // A parked move is a cut the history has taken back (`document_rewound`).
        let Some(cut) = self
            .clipboard
            .cut_move
            .as_ref()
            .filter(|c| c.parked.is_none())
        else {
            return false;
        };
        let roots: Vec<NodeId> = placements
            .iter()
            .filter_map(|p| p.nodes.first().map(|n| n.id()))
            .collect();
        if cut.stamp != self.clipboard.stamp
            || !doc.is_page(cut.doc_page)
            || cut.roots != roots
            || placements
                .iter()
                .flat_map(|p| &p.nodes)
                .any(|n| doc.contains(n.id()))
        {
            return false;
        }
        let cut = self.clipboard.cut_move.take().expect("read above");
        let mut ops = build::missing_image_ops(doc, images);
        let mut added: std::collections::HashMap<NodeId, usize> = Default::default();
        for p in placements {
            let root = p.nodes[0].id();
            let at = p
                .index
                .unwrap_or_else(|| doc.get(p.parent).map(|n| n.children().len()).unwrap_or(0));
            let shift = added.entry(p.parent).or_default();
            ops.push(Operation::InsertSubtree {
                nodes: p.nodes.clone(),
                parent: p.parent,
                index: at + *shift,
            });
            *shift += 1;
            ops.push(Operation::SetTransform {
                id: root,
                transform: mastik_core::kurbo::Affine::translate(offset) * p.nodes[0].transform(),
            });
        }
        // Every link the delete took where the node still holds what it left (a nested
        // copy was climbed to its own main, not just unlinked). A node relinked since, or
        // whose swap's main has gone, is left as it is.
        for t in &cut.links {
            let Some(n) = doc.get(t.id) else { continue };
            if (n.link(), n.swap()) != t.left
                || t.was
                    .1
                    .is_some_and(|s| !doc.get(s).is_some_and(|s| s.component()))
            {
                continue;
            }
            ops.push(Operation::SetLink {
                id: t.id,
                link: Some(t.was.0),
            });
            if n.swap() != t.was.1 {
                ops.push(Operation::SetSwap {
                    id: t.id,
                    swap: t.was.1,
                });
            }
        }
        if !self.session.commit(Transaction(ops)) {
            return false;
        }
        self.session
            .info(format!("{verb} {}", crate::ui::count(roots.len(), "layer")));
        self.session.selection.set(roots);
        true
    }

    /// *Paste to replace*: each selected layer gives way to a copy of the whole clipboard,
    /// the copy's box centred on the layer's and in its slot of its parent, so several
    /// copied layers replace each target together. Locked targets are skipped. One undo
    /// step; the copies end selected.
    pub(crate) fn paste_to_replace(&mut self) {
        if matches!(self.take_clipboard(), Clipboard::Layers) {
            self.replace_with_clipboard();
        }
    }

    /// [`Self::paste_to_replace`] once the clipboard is known to hold layers.
    pub(super) fn replace_with_clipboard(&mut self) {
        let Some(clip) = self.clip_here() else {
            return;
        };
        let Some(from) = self.clip_box(&clip) else {
            return;
        };
        let doc = &self.session.doc;
        let targets: Vec<NodeId> = build::outermost(doc, self.session.selection.ids())
            .into_iter()
            .filter(|id| !mastik_core::query::is_effectively_locked(doc, *id))
            .collect();
        let mut placements = Vec::new();
        for target in &targets {
            let Some(parent) = doc.get(*target).and_then(|n| n.parent()) else {
                continue;
            };
            let Some(bounds) = self.session.resolved.world_bounds(*target) else {
                continue;
            };
            // Above the target, which goes: the copies take its slot.
            let index = doc
                .get(parent)
                .and_then(|p| p.children().iter().position(|c| c == target))
                .map(|i| i + 1);
            placements.extend(self.rebased_placements(
                &clip,
                parent,
                bounds.center() - from.center(),
                |_| index,
            ));
        }
        if placements.is_empty() {
            return;
        }
        let (tx, created) = match mastik_core::kit::insert_carrying(
            &self.session.doc,
            &mut self.session.ids,
            &clip.kits,
            &clip.vars.tokens,
            &placements,
            Vec2::ZERO,
        ) {
            Ok(built) => built,
            Err(e) => {
                let why = self.carry_refused(&e);
                return self.session.fail(why);
            }
        };
        let doc = &self.session.doc;
        let mut ops = build::missing_image_ops(doc, &clip.images);
        ops.extend(tx.0);
        // A frame's guides go before the frame, as `delete_layers` orders them.
        ops.extend(build::guides_of(doc, &targets));
        ops.extend(targets.iter().map(|id| Operation::DeleteNode { id: *id }));
        ops.extend(mastik_core::component::relink_for_delete(doc, &targets));
        if self.session.commit(Transaction(ops)) {
            let mut said = format!("Replaced {}", crate::ui::count(targets.len(), "layer"));
            if let Some(note) = baked_note(&clip.baked_brushes) {
                said.push_str(&format!(" · {note}"));
            }
            self.session.info(said);
            self.session.selection.set(created);
        }
    }
}

#[cfg(test)]
mod guide_copy_tests {
    use super::*;
    use mastik_core::{GuideAxis, IdSource};

    /// A copy of a guide keeps its axis, colour and owning frame, and steps along its axis.
    #[test]
    fn a_pasted_guide_keeps_its_axis_colour_and_scope() {
        let mut ids = IdSource::new(0x9A57E);
        let frame = ids.mint();
        let page = ids.mint();
        let red = mastik_core::peniko::Color::from_rgba8(200, 30, 60, 255);

        let scoped = Guide {
            id: GuideId(ids.mint()),
            axis: GuideAxis::Vertical,
            position: 120.0,
            color: Some(red),
            owner: frame,
        };
        let fresh = GuideId(ids.mint());
        let copy = pasted_guide(&scoped, fresh, scoped.owner, GUIDE_PASTE_OFFSET);
        assert_eq!(copy.id, fresh, "a copy is its own guide");
        assert_eq!(copy.axis, GuideAxis::Vertical);
        assert_eq!(
            copy.color,
            Some(red),
            "a recoloured guide copies recoloured"
        );
        assert_eq!(copy.owner, frame, "and stays in its frame");
        assert_eq!(copy.position, 120.0 + GUIDE_PASTE_OFFSET);

        // A global guide copies global.
        let global = Guide {
            id: GuideId(ids.mint()),
            axis: GuideAxis::Horizontal,
            position: -40.5,
            color: None,
            owner: page,
        };
        let copy = pasted_guide(&global, GuideId(ids.mint()), page, GUIDE_PASTE_OFFSET);
        assert_eq!(copy.owner, page);
        assert_eq!(
            copy.color, None,
            "still following the default, not frozen to it"
        );
        assert_eq!(copy.position, -40.5 + GUIDE_PASTE_OFFSET);
    }

    /// A guide whose frame was deleted falls back to the canvas; `pasted_guide` honours
    /// the owner it is handed.
    #[test]
    fn a_pasted_guide_whose_frame_is_gone_lands_on_the_canvas() {
        let mut ids = IdSource::new(0x9A57E);
        let gone = ids.mint();
        let page = ids.mint();
        let orphan = Guide {
            id: GuideId(ids.mint()),
            axis: GuideAxis::Vertical,
            position: 60.0,
            color: None,
            owner: gone,
        };
        // What `paste_guides` computes when `doc.contains(gone)` is false.
        let copy = pasted_guide(&orphan, GuideId(ids.mint()), page, GUIDE_PASTE_OFFSET);
        assert_eq!(copy.owner, page);
        // The number is carried across unchanged (nothing to reproject against).
        assert_eq!(copy.position, 60.0 + GUIDE_PASTE_OFFSET);
    }

    /// A guide steps by the layers' default paste offset, whatever Settings says.
    #[test]
    fn a_guide_steps_by_the_default_paste_offset() {
        assert_eq!(
            GUIDE_PASTE_OFFSET,
            crate::prefs::CanvasPrefs::default().paste_offset()
        );
    }

    /// *Paste here* aims from the recorded source box, so it works after a cut; with no
    /// box it falls back to the fixed step.
    #[test]
    fn paste_here_aims_from_the_recorded_box_and_not_from_the_layers() {
        // Off the origin on both axes, so a centre confused with a corner cannot pass.
        let from = Rect::new(100.0, 40.0, 140.0, 60.0);
        assert_eq!(from.center(), Point::new(120.0, 50.0));

        let pointer = Point::new(300.0, 200.0);
        let step = Vec2::new(20.0, 20.0);
        let aim = paste_aim(Some(from), pointer, step);
        assert_eq!(aim, Vec2::new(180.0, 150.0));
        assert_eq!(from.center() + aim, pointer);

        // A pointer inside the source box aims backwards.
        assert_eq!(
            paste_aim(Some(from), Point::new(110.0, 45.0), step),
            Vec2::new(-10.0, -5.0)
        );

        // No box: the chord's own step.
        assert_eq!(paste_aim(None, pointer, step), step);
    }

    /// A guide pasted in place keeps its own number. Which caller passes zero is not
    /// tested: `owns_the_clipboard` is permanently `false` under `CLIPBOARD_OFF`.
    #[test]
    fn a_guide_pasted_in_place_keeps_its_own_number() {
        let mut ids = IdSource::new(0x9A57E);
        let page = ids.mint();
        let guide = Guide {
            id: GuideId(ids.mint()),
            axis: GuideAxis::Horizontal,
            position: -40.5,
            color: None,
            owner: page,
        };
        let copy = pasted_guide(&guide, GuideId(ids.mint()), page, 0.0);
        assert_eq!(
            copy.position, -40.5,
            "a step of zero is the whole of paste in place"
        );
        assert_ne!(copy.id, guide.id, "and it is still its own guide");
    }

    /// A locked paste still reports the guides it made, though they are not selected.
    /// flip: count `selection.guides()` → fails at the locked "Pasted 3 guides" assertion
    #[test]
    fn a_paste_counts_the_guides_it_made_even_when_they_cannot_be_selected() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);

        for locked in [true, false] {
            let mut app = MastikApp::headless(&ctx);
            app.switches.lock_guides = locked;
            let mut ids = IdSource::new(0x6C0C);
            app.clipboard.guides = Some(
                [40.0, 90.0, 150.0]
                    .into_iter()
                    .map(|position| Guide {
                        id: GuideId(ids.mint()),
                        axis: GuideAxis::Vertical,
                        position,
                        color: None,
                        owner: app.session.page,
                    })
                    .collect(),
            );
            assert!(app.paste_guides(GUIDE_PASTE_OFFSET), "the paste ran");
            assert_eq!(
                app.session.status().text,
                "Pasted 3 guides",
                "locked = {locked}"
            );
            assert_eq!(
                app.session.doc.guides().len(),
                3,
                "and the guides really are in the document, locked = {locked}"
            );
        }
    }
}

#[cfg(test)]
mod copy_as_png_tests {
    use super::{CopySubject, MastikApp, copy_subject};
    use mastik_core::kurbo::{Affine, Size};
    use mastik_core::peniko::Color;
    use mastik_core::{
        Brush, Document, Fill, IdSource, NodeKind, Operation, Resolved, Transaction,
    };

    /// A 100×60 rect at world (30, 20), on its own under the root.
    fn one_rect() -> (Document, Resolved, mastik_core::NodeId) {
        let mut ids = IdSource::new(0x9E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let rect = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(100.0, 60.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((30.0, 20.0))),
            name: None,
        }]))
        .expect("build");
        doc.apply(&Transaction(vec![Operation::SetFills {
            id: rect,
            fills: mastik_core::item::keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(200, 40, 60, 255)).into(),
                visible: true,
            }]),
        }]))
        .expect("paint");
        let res = Resolved::rebuild(&doc);
        (doc, res, rect)
    }

    /// With the clipboard out of reach (a headless app), *Copy as PNG* says so and
    /// starts no render it could not deliver.
    ///
    /// flip: `copy_as_png` asking `clipboard_is_reachable` after spawning the render
    /// → fails at "no render".
    #[test]
    fn copy_as_png_without_a_clipboard_renders_nothing() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let (doc, _, rect) = one_rect();
        app.session.doc = doc;
        app.session.resolved = Resolved::rebuild(&app.session.doc);
        app.session.selection.set_one(rect);
        app.copy_as_png(1);
        assert_eq!(
            app.session.status().text,
            "Copying to the clipboard is off in this build"
        );
        assert!(app.png_copy.is_none(), "no render");
    }

    /// A copy made while *Copy as PNG* still renders wins: the picture is dropped
    /// rather than written over the newer copy when it lands.
    /// flip: `poll_png_copy` without its `CopyText` check → fails at "dropped".
    #[test]
    fn a_newer_copy_drops_a_png_still_rendering() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let (doc, _, rect) = one_rect();
        app.session.doc = doc;
        app.session.resolved = Resolved::rebuild(&app.session.doc);
        app.session.selection.set_one(rect);
        let (_keep, never) = std::sync::mpsc::channel::<()>();
        let pending = crate::infra::job::Job::spawn("test-png", &ctx, move || {
            let _ = never.recv();
            None
        });
        app.png_copy = Some((pending, 1));
        let mut frame = eframe::Frame::_new_kittest();
        let input = |events| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1320.0, 820.0),
            )),
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input(Vec::new()), |ui| {
            eframe::App::ui(&mut app, ui, &mut frame)
        });
        assert!(app.png_copy.is_some(), "fixture: still rendering");
        let _ = ctx.run_ui(input(vec![egui::Event::Copy]), |ui| {
            eframe::App::ui(&mut app, ui, &mut frame)
        });
        assert!(app.png_copy.is_none(), "dropped");
    }

    /// *Copy as PNG* hands the clipboard raw RGBA at one device pixel per world unit.
    /// flip: encode with `png_of` → fails at the byte count; `scale: 2.0` → fails at
    /// the size
    #[test]
    fn the_clipboard_picture_is_raw_pixels_at_one_to_one() {
        let (doc, res, rect) = one_rect();
        let bounds = mastik_export::extent(&res, &[rect]).expect("the rect has bounds");
        assert_eq!(
            (bounds.width(), bounds.height()),
            (100.0, 60.0),
            "the fixture is not the rect this test thinks it is"
        );

        let raster =
            MastikApp::png_for_the_clipboard(&doc, &res, &CopySubject::Layers(vec![rect]), 1)
                .expect("a rect with bounds rasterizes");

        assert_eq!(
            (raster.width, raster.height),
            (100, 60),
            "1:1 means one device pixel per world unit and no multiplier"
        );
        assert_eq!(
            raster.rgba.len(),
            100 * 60 * 4,
            "the clipboard takes raw RGBA — an encoded PNG would be some other length"
        );
    }

    /// *Copy as PNG 2×* doubles both sides.
    ///
    /// flip: `png_for_the_clipboard` ignoring `scale` → fails at the size.
    #[test]
    fn the_2x_row_copies_twice_the_pixels() {
        let (doc, res, rect) = one_rect();
        let raster =
            MastikApp::png_for_the_clipboard(&doc, &res, &CopySubject::Layers(vec![rect]), 2)
                .expect("a rect with bounds rasterizes");
        assert_eq!((raster.width, raster.height), (200, 120));
    }

    /// A lone slice copies the region it exports, drawn through by the page's
    /// layers, and a slice among layers is left out of their picture.
    /// flip: `copy_subject` without its slice arm → fails at "a region".
    #[test]
    fn a_slice_copies_its_region() {
        let (mut doc, _, rect) = one_rect();
        let slice = mastik_core::IdSource::new(0x511C).mint();
        let page = doc.page_of(rect).expect("a page");
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: slice,
            parent: page,
            index: 1,
            kind: NodeKind::Slice {
                size: mastik_core::kurbo::Size::new(20.0, 20.0),
            },
            transform: None,
            name: None,
        }]))
        .expect("a slice");
        let res = Resolved::rebuild(&doc);
        let at = res.world_bounds(rect).expect("the rect's box").origin();
        doc.apply(&Transaction(vec![Operation::SetTransform {
            id: slice,
            transform: mastik_core::kurbo::Affine::translate(at.to_vec2()),
        }]))
        .expect("over the rect");
        let res = Resolved::rebuild(&doc);

        let subject = copy_subject(&doc, &res, &[slice]);
        assert!(matches!(subject, CopySubject::Region(..)), "a region");
        let raster = MastikApp::png_for_the_clipboard(&doc, &res, &subject, 1).expect("a picture");
        assert_eq!((raster.width, raster.height), (20, 20));
        assert!(raster.rgba.chunks(4).any(|p| p[3] > 0), "the rect under it");
        assert!(
            matches!(copy_subject(&doc, &res, &[slice, rect]), CopySubject::Layers(ids) if ids == [rect]),
            "left out among layers"
        );
    }

    /// An empty selection has no extent, and the row says so instead of putting a
    /// 1×1 or a panic on the clipboard.
    #[test]
    fn nothing_selected_is_no_picture_rather_than_an_empty_one() {
        let (doc, res, _) = one_rect();
        assert!(
            MastikApp::png_for_the_clipboard(&doc, &res, &CopySubject::Layers(Vec::new()), 1)
                .is_none()
        );
    }
}

/// *Paste properties* says what its bindings landed as.
#[cfg(test)]
mod paste_properties_report_tests {
    use super::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::peniko::Color;
    use mastik_core::style::{Style, StyleValue};
    use mastik_core::{
        BrushSource, Cell, Document, Fill, IdSource, Mode, NodeId, NodeKind, Operation, Stroke,
        Transaction, VarId, VarKind, Variable, item::keyed_by_position,
    };

    fn rect(id: NodeId, parent: NodeId) -> Operation {
        Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(50.0, 50.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }
    }

    fn colour(ids: &mut IdSource, mode: mastik_core::ModeId, name: &str) -> (VarId, Operation) {
        let id = ids.mint_var();
        let op = Operation::AddVariable {
            var: Variable {
                id,
                name: name.into(),
                kind: VarKind::Color,
                cells: [(mode, Cell::Color(Color::from_rgba8(0, 0, 255, 255)))].into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        };
        (id, op)
    }

    fn bound(var: VarId) -> BrushSource {
        BrushSource::Bound { var, alpha: 1.0 }
    }

    /// A paste over a bound stroke width or opacity names the binding it takes away.
    /// flip: remove `paints_overwritten`'s `SetOpacityVar` arm, or read its strokes
    /// without `width_var` → fails at "names w and x"
    #[test]
    fn a_paste_names_a_bound_width_and_opacity_it_takes_away() {
        use mastik_core::variable::{Cell, Mode, VarKind, Variable};
        let mut ids = mastik_core::IdSource::new(0x7A);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let (rect, mode) = (ids.mint(), ids.mint_mode());
        let [w, x, y] = [(); 3].map(|_| ids.mint_var());
        let number = |id, name: &str| Operation::AddVariable {
            var: Variable {
                id,
                name: name.into(),
                kind: VarKind::Number,
                cells: [(mode, Cell::Number(2.0))].into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        };
        let stroke = |width_var| {
            mastik_core::item::keyed_by_position([mastik_core::Stroke {
                width: 2.0,
                width_var,
                ..Default::default()
            }])
        };
        doc.apply(&Transaction(vec![
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Default".into(),
                },
                index: 0,
                cells: vec![],
            },
            number(w, "w"),
            number(x, "x"),
            number(y, "y"),
            Operation::CreateNode {
                id: rect,
                parent: root,
                index: 0,
                kind: NodeKind::Rect {
                    size: mastik_core::kurbo::Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetStrokes {
                id: rect,
                strokes: stroke(Some(w)),
            },
            Operation::SetOpacityVar {
                id: rect,
                var: Some(x),
            },
        ]))
        .unwrap();
        let tx = Transaction(vec![
            Operation::SetStrokes {
                id: rect,
                strokes: stroke(None),
            },
            Operation::SetOpacityVar {
                id: rect,
                var: Some(y),
            },
        ]);
        assert_eq!(
            crate::app::paints_overwritten(&doc, &tx),
            vec!["w".to_string(), "x".to_string()],
            "names w and x"
        );
    }

    /// A paste into another document says what it rebound (found again by name) and
    /// what it detached. flip: `properties_landing` or `paints_overwritten`
    /// answering empty → fails at the status assertion
    #[test]
    fn a_paste_into_another_document_says_what_it_rebound_and_detached() {
        let mut ids = IdSource::new(0xA1A);
        let mut there = Document::new(ids.mint());
        let mode = ids.mint_mode();
        let (brand, add_brand) = colour(&mut ids, mode, "brand/primary");
        let (only, add_only) = colour(&mut ids, mode, "only/there");
        let src = ids.mint();
        there
            .apply(&Transaction(vec![
                Operation::AddMode {
                    collection: mastik_core::variable::CollectionId::FIRST,
                    mode: Mode {
                        id: mode,
                        name: "Mode 1".into(),
                    },
                    index: 0,
                    cells: vec![],
                },
                add_brand,
                add_only,
                rect(src, there.first_page()),
                Operation::SetFills {
                    id: src,
                    fills: keyed_by_position([Fill {
                        brush: bound(brand),
                        visible: true,
                    }]),
                },
                Operation::SetStrokes {
                    id: src,
                    strokes: keyed_by_position([Stroke {
                        brush: bound(only),
                        width: 2.0,
                        ..Default::default()
                    }]),
                },
            ]))
            .expect("the copying document");
        let props = mastik_core::build::properties_of(&there, src).expect("a rect's properties");

        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xB2B);
        app.session.adopt_document(Document::new(ids.mint()), None);
        let root = app.session.doc.first_page();
        let ids = &mut app.session.ids;
        let mode = ids.mint_mode();
        let (_, add_brand) = colour(ids, mode, "brand/primary");
        let (local, add_local) = colour(ids, mode, "local/x");
        let (a, b, style) = (ids.mint(), ids.mint(), ids.mint_style());
        let red = keyed_by_position([Fill {
            brush: Color::from_rgba8(255, 0, 0, 255).into(),
            visible: true,
        }]);
        assert!(app.commit_edit(Transaction(vec![
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Mode 1".into(),
                },
                index: 0,
                cells: vec![],
            },
            add_brand,
            add_local,
            rect(a, root),
            rect(b, root),
            Operation::SetFills {
                id: a,
                fills: red.clone(),
            },
            Operation::AddStyle {
                style: Style {
                    id: style,
                    name: "Surface".into(),
                    value: StyleValue::Fills(red),
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::SetFillStyle {
                id: a,
                style: Some(style),
            },
            Operation::SetFills {
                id: b,
                fills: keyed_by_position([Fill {
                    brush: bound(local),
                    visible: true,
                }]),
            },
        ])));
        assert_eq!(app.session.doc.get(a).unwrap().styles().fills, Some(style));

        app.clipboard.properties = Some(props);
        app.session.selection.set(vec![a, b]);
        app.paste_properties();

        let doc = &app.session.doc;
        assert_eq!(doc.get(a).unwrap().styles().fills, None, "the style cut");
        let fill = doc.get(b).unwrap().paint().fills[0].brush.var();
        let here = doc.variables().by_name("brand/primary").map(|v| v.id);
        assert_eq!(
            fill, here,
            "the fill rebound to this document's brand/primary"
        );
        assert_eq!(
            app.session.status().text,
            "Pasted properties onto 2 layers · Rebound brand/primary · \
             Detached 3 styles and variables"
        );
    }
}

#[cfg(test)]
mod clipboard_gate_tests {
    //! Two threads opening the OS clipboard at once corrupt the heap, so
    //! `with_clipboard` serialises them behind a gate.

    /// The gate holds under eight threads doing nothing but opening it; the test only
    /// reads, never overwriting the developer's clipboard.
    ///
    /// flip: opening `arboard::Clipboard::new()` without `with_clipboard`'s `GATE` → the binary aborts with `STATUS_HEAP_CORRUPTION`, naming no test
    #[test]
    fn eight_threads_can_read_the_clipboard_at_once() {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                std::thread::spawn(|| {
                    for _ in 0..16 {
                        let _ = super::with_clipboard(|c| c.get_text().ok());
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().expect("a reader thread came back");
        }
    }

    /// A headless app takes the OS clipboard off the table for the whole process.
    ///
    /// The check sits in the callers, so the test above can still reach a real
    /// handle. The flag is one-way, so this builds its own app.
    ///
    /// flip: dropping the `CLIPBOARD_OFF.store` from `MastikApp::headless` → fails at the first assertion (the reader assertions pass on an empty clipboard)
    #[test]
    fn a_headless_app_cannot_reach_the_clipboard() {
        let ctx = crate::theme::test_context();
        let _app = super::MastikApp::headless(&ctx);

        assert!(
            !super::clipboard_is_reachable(),
            "building a headless app is what closes it"
        );
        assert_eq!(
            super::system_clipboard_text(),
            None,
            "so the text reader answers an empty clipboard"
        );
        assert!(
            !super::system_clipboard_has_image(),
            "and the picture reader answers no"
        );
    }
}

#[cfg(test)]
mod clipboard_crossing_tests {
    //! A layer copied in one window pastes as a layer in another. One process stands
    //! in for two (`headless` sets `CLIPBOARD_OFF`); the text from `copy_selection`
    //! alone must rebuild the layers.

    use super::{Clipboard, MastikApp};
    use mastik_core::kurbo::Size;
    use mastik_core::{
        Fill, IdSource, NodeId, NodeKind, Operation, Transaction, image::image_brush,
    };

    /// Every node reachable from the root, which is what a paste adds to.
    fn node_ids(app: &MastikApp) -> Vec<NodeId> {
        fn walk(doc: &mastik_core::Document, id: NodeId, out: &mut Vec<NodeId>) {
            out.push(id);
            let Some(node) = doc.get(id) else { return };
            for c in node.children() {
                walk(doc, *c, out);
            }
        }
        let mut out = Vec::new();
        walk(&app.session.doc, app.session.doc.first_page(), &mut out);
        out
    }

    /// Copy two groups in one app, hand the clipboard text to a second, and the six
    /// nodes arrive as layers with ids minted by the second.
    ///
    /// flip: `stamp_clipboard(ctx, heading)` in place of the payload write → fails at the `Clipboard::Layers` assertion
    #[test]
    fn a_copy_from_another_window_pastes_as_layers_with_fresh_ids() {
        let ctx = crate::theme::test_context();
        let (mut source, g1, g2, _) = crate::app::verbs::ungroup_tests::app_with_two_groups(&ctx);
        assert_eq!(
            source.session.selection.ids(),
            [g1, g2],
            "the fixture is not in the state this test is about — an empty \
             selection copies nothing and every assertion below would be vacuous"
        );

        let text = source
            .copy_selection(&ctx)
            .expect("a layer copy writes the clipboard");
        let from_source = node_ids(&source);

        let mut target = MastikApp::headless(&ctx);
        let before = node_ids(&target);

        assert!(
            matches!(target.adopt_clip_text(text), Clipboard::Layers),
            "the text a copy leaves behind is enough to recognise it as ours"
        );
        assert!(target.paste_clipboard(), "and enough to paste it");

        let after = node_ids(&target);
        assert_eq!(
            after.len() - before.len(),
            6,
            "two groups of two rects each, and the groups themselves"
        );
        let arrived: Vec<NodeId> = after
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect();
        assert!(
            arrived.iter().all(|id| !from_source.contains(id)),
            "and not one of them kept the id it had in the window it came from"
        );
    }

    /// The picture crosses too: the target never holds the image entry, and pasting
    /// twice must add it once (`missing_image_ops`).
    ///
    /// flip: `images: Vec::new()` in `adopt_clip_text`'s `Clip` → fails at the `image(&id)` assertion
    #[test]
    fn a_copy_from_another_window_brings_its_pictures() {
        let ctx = crate::theme::test_context();
        let mut source = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xB17E);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let rect = ids.mint();
        let id = mastik_core::ImageId("a-photo".into());
        let entry = mastik_core::ImageEntry {
            source: mastik_core::ImageSource::Embedded(vec![9, 8, 7, 6].into()),
            format: mastik_core::ImageFormat::Png,
            width: 2,
            height: 2,
        };
        doc.apply(&Transaction(vec![
            Operation::AddImage {
                id: id.clone(),
                entry: entry.clone(),
            },
            Operation::CreateNode {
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
            },
            Operation::SetFills {
                id: rect,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: image_brush(id.clone()).into(),
                    visible: true,
                }]),
            },
        ]))
        .expect("a rect painted with a picture");
        source.session.adopt_document(doc, None);
        source.session.selection.set_one(rect);

        let text = source
            .copy_selection(&ctx)
            .expect("a layer copy writes the clipboard");

        let mut target = MastikApp::headless(&ctx);
        assert!(
            target.session.doc.image(&id).is_none(),
            "the fixture must reach the state: a target that already held the \
             entry would pass this test without anything crossing"
        );
        assert!(matches!(target.adopt_clip_text(text), Clipboard::Layers));
        assert!(target.paste_clipboard(), "the layer pastes");

        assert_eq!(
            target.session.doc.image(&id),
            Some(&entry),
            "the bytes crossed with the layer that keys into them — a node \
             carries the key and the document carries the picture"
        );

        assert!(target.paste_clipboard(), "and it pastes a second time");
        assert_eq!(
            target.session.doc.image(&id),
            Some(&entry),
            "with the table entry added once, not twice — `missing_image_ops` \
             filters on `!doc.has_image(id)` and this is what says so"
        );
    }

    /// Ordinary text is not mistaken for a copy, which keeps `Ctrl+V` over a sentence working.
    ///
    /// flip: `io::clip::read` answering `Some(parse(text))` for unfenced text → fails at the `Foreign` assertion, at `Unreadable`
    #[test]
    fn ordinary_text_is_not_mistaken_for_a_copy() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        assert!(
            matches!(
                app.adopt_clip_text("a sentence copied in a browser".to_string()),
                Clipboard::Foreign
            ),
            "no fence, so the caller's markup and text arms get it"
        );
        assert!(
            app.clipboard.layers.is_none(),
            "and nothing was adopted on the way past"
        );
    }

    /// A copy this build cannot read stops the paste rather than becoming a text layer.
    ///
    /// flip: folding `Unreadable` into `Foreign` at `adopt_clip_text`'s error arm → fails at the `Unreadable` assertion
    #[test]
    fn an_unreadable_copy_is_reported_rather_than_pasted_as_text() {
        let ctx = crate::theme::test_context();
        let (mut source, _, _, _) = crate::app::verbs::ungroup_tests::app_with_two_groups(&ctx);
        let text = source.copy_selection(&ctx).unwrap();
        let bumped = text.replace(
            &format!(
                "\"schema_version\":{}",
                mastik_core::io::CURRENT_SCHEMA_VERSION
            ),
            "\"schema_version\":9999",
        );
        assert_ne!(bumped, text, "the fixture really was rewritten");

        let mut target = MastikApp::headless(&ctx);
        assert!(
            matches!(target.adopt_clip_text(bumped), Clipboard::Unreadable),
            "ours, and unreadable — which is not the same answer as not ours"
        );
        assert!(
            matches!(
                target.session.status().kind,
                crate::session::StatusKind::Error
            ),
            "and the user is told, because nothing else in the paste path will"
        );
    }

    /// A path drawn with a live brush, copied without its brush and pasted into a
    /// document that lacks it, lands baked and the status line names the brush.
    /// flip: `insert_all` without `baked_note` → fails at "names the brush".
    #[test]
    fn a_paste_that_bakes_a_brush_says_so() {
        use mastik_core::apply_brush::{Art, Mode};
        use mastik_core::kurbo::{BezPath, Size};
        let ctx = crate::theme::test_context();
        let mut source = MastikApp::headless(&ctx);
        let page = source.session.doc.first_page();
        let (path, leaf) = (source.session.ids.mint(), source.session.ids.mint());
        let mut line = BezPath::new();
        line.move_to((0.0, 300.0));
        line.line_to((600.0, 300.0));
        assert!(source.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: path,
                parent: page,
                index: 0,
                kind: NodeKind::Path {
                    path: line,
                    corner_radii: Vec::new(),
                    corner_smoothing: 0.0,
                    mirror: Default::default(),
                },
                transform: None,
                name: Some("Line".into()),
            },
            Operation::CreateNode {
                id: leaf,
                parent: page,
                index: 1,
                kind: NodeKind::Ellipse {
                    size: Size::new(60.0, 20.0),
                    arc: Default::default(),
                },
                transform: None,
                name: Some("Leaf".into()),
            },
            Operation::SetBrush {
                id: path,
                brush: Some(mastik_core::live_brush::BrushLink::new(
                    leaf,
                    Mode::Art(Art::DEFAULT),
                )),
            },
        ])));
        source.session.selection.set(vec![path]);
        let text = source.copy_selection(&ctx).expect("a layer copy");
        let mut target = MastikApp::headless(&ctx);
        assert!(matches!(target.adopt_clip_text(text), Clipboard::Layers));
        assert!(target.paste_clipboard_at(mastik_core::kurbo::Vec2::ZERO));
        let pasted =
            mastik_core::build::subtree_nodes(&target.session.doc, target.session.selection.ids());
        assert!(
            !pasted.is_empty()
                && mastik_core::live_brush::brushed_in(&target.session.doc, &pasted).is_empty(),
            "the paste is baked"
        );
        assert_eq!(
            target.session.status().text,
            "Pasted 1 layer · Leaf is not in this document, so its brush was baked",
            "names the brush"
        );
    }

    /// The receipt (a length and a hash) says yes to exactly the text a copy wrote
    /// and no to anything else, and holds none of it.
    ///
    /// flip: `ClipStamp::of` hashing nothing → fails at "a text of the same length that is not ours"
    #[test]
    fn the_receipt_answers_exactly_the_text_written_and_holds_none_of_it() {
        let ctx = crate::theme::test_context();
        let (mut source, _, _, _) = crate::app::verbs::ungroup_tests::app_with_two_groups(&ctx);
        let text = source.copy_selection(&ctx).expect("a layer copy");
        assert!(
            text.len() > 200,
            "the fixture: a payload, not a name — {} bytes",
            text.len()
        );

        assert!(
            source.owns_the_clipboard(Some(&text)),
            "the text written is ours"
        );
        let mut same_len = text.clone().into_bytes();
        let last = same_len.len() - 1;
        same_len[last] = if same_len[last] == b'}' { b']' } else { b'}' };
        let same_len = String::from_utf8(same_len).unwrap();
        assert!(
            !source.owns_the_clipboard(Some(&same_len)),
            "a text of the same length that is not ours"
        );
        assert!(
            !source.owns_the_clipboard(Some(&format!("{text} "))),
            "a longer one"
        );
        assert!(!source.owns_the_clipboard(None), "and an empty clipboard");
        assert!(
            std::mem::size_of_val(&source.clipboard.stamp) <= 24,
            "and the receipt is a fixed size, whatever was copied"
        );

        let mut target = MastikApp::headless(&ctx);
        assert!(matches!(
            target.adopt_clip_text(text.clone()),
            Clipboard::Layers
        ));
        assert!(
            target.owns_the_clipboard(Some(&text)),
            "an adopted copy is stamped, so a second paste takes the fast path"
        );
    }
}

#[cfg(test)]
mod paste_target_tests {
    use super::MastikApp;
    use mastik_core::kurbo::{Affine, Point, Size, Vec2};

    /// The default paste offset, which these tests place by.
    const PASTE_OFFSET: Vec2 = Vec2::new(20.0, 20.0);
    use mastik_core::{IdSource, NodeId, NodeKind, Operation, Transaction};

    struct F {
        app: MastikApp,
        ctx: eframe::egui::Context,
        /// Frames at (0, 0) and (500, 0), 200 square.
        a: NodeId,
        b: NodeId,
        /// 20 square at (10, 10) in `a`.
        r: NodeId,
        /// 40 square at (1000, 1000) on the canvas.
        q: NodeId,
    }

    fn fixture() -> F {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x9A57);
        let root = app.session.doc.first_page();
        let [a, b, r, q] = [(); 4].map(|_| ids.mint());
        let at = |id, parent, kind, x: f64, y: f64| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: Some(Affine::translate((x, y))),
            name: None,
        };
        let square = |s: f64| NodeKind::Rect {
            size: Size::new(s, s),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let frame = || NodeKind::Artboard {
            size: Size::new(200.0, 200.0),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        assert!(app.session.commit(Transaction(vec![
            at(a, root, frame(), 0.0, 0.0),
            at(b, root, frame(), 500.0, 0.0),
            at(r, a, square(20.0), 10.0, 10.0),
            at(q, root, square(40.0), 1000.0, 1000.0),
        ])));
        F {
            app,
            ctx,
            a,
            b,
            r,
            q,
        }
    }

    fn centre(app: &MastikApp, id: NodeId) -> Point {
        app.session.resolved.world_bounds(id).unwrap().center()
    }

    /// A paste with one other frame selected lands inside it, centred on it when its own
    /// place is outside the frame.
    /// flip: `paste_into_selected_frame` keeping `offset` whatever the overlap → fails at
    /// "centred on the frame".
    #[test]
    fn a_paste_onto_a_selected_frame_lands_inside_it() {
        let F {
            mut app, ctx, b, r, ..
        } = fixture();
        app.session.selection.set_one(r);
        app.copy_selection(&ctx);
        app.session.selection.set_one(b);
        assert!(app.paste_into_selected_frame(PASTE_OFFSET, true));
        let pasted = app
            .session
            .selection
            .single()
            .expect("the paste is selected");
        assert_ne!(pasted, r);
        assert_eq!(app.session.doc.get(pasted).unwrap().parent(), Some(b));
        let c = centre(&app, pasted);
        assert!(
            (c - Point::new(600.0, 100.0)).hypot() < 1e-6,
            "centred on the frame: {c:?}"
        );
    }

    /// An icon's frame takes neither a paste nor a layer moved over it.
    /// flip: `paste_into_selected_frame` without `is_icon_frame` → fails at "a
    /// paste"; `FrameIndex::boxes` without it → fails at "a move".
    #[test]
    fn an_icons_frame_takes_no_paste_and_no_move() {
        let F {
            mut app, ctx, b, q, ..
        } = fixture();
        // Above the starter document's own frame, which lies under it.
        let top = app.child_count(app.session.page) - 1;
        assert!(
            app.session
                .commit(Transaction(vec![Operation::Reorder { id: b, index: top }]))
        );
        app.session.selection.set_one(q);
        app.copy_selection(&ctx);
        let over = centre(&app, b) - centre(&app, q);
        assert_eq!(
            app.move_destination(q, over),
            Some(b),
            "the fixture: a plain frame takes it"
        );
        let spec = crate::assets::sets::SetSpec::by_key("lucide").unwrap();
        let credit = crate::assets::place::icon_credit(spec, "2026-11-08");
        let art = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: art,
                parent: b,
                index: 0,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            },
            Operation::SetCredit {
                id: b,
                credit: Some(Box::new(credit)),
            },
        ])));
        assert_ne!(app.move_destination(q, over), Some(b), "a move");
        app.session.selection.set_one(b);
        assert!(
            !app.paste_into_selected_frame(PASTE_OFFSET, true),
            "a paste"
        );
    }

    /// The ordinary paste lands the Settings paste offset from its original: 35 to the
    /// right and down, and on top of it at 0.
    /// flip: `paste_clipboard` passing a fixed 20 → fails at the 35 case.
    #[test]
    fn a_paste_lands_the_settings_offset_away() {
        for d in [35.0, 0.0] {
            let F {
                mut app, ctx, q, ..
            } = fixture();
            app.prefs.canvas.paste_offset = d as u16;
            app.session.selection.set_one(q);
            app.copy_selection(&ctx);
            assert!(app.paste_clipboard());
            let pasted = app.session.selection.single().expect("the paste");
            assert_ne!(pasted, q, "the fixture: a new layer");
            let moved = centre(&app, pasted) - centre(&app, q);
            assert!(
                (moved - Vec2::new(d, d)).hypot() < 1e-6,
                "offset {d}: moved {moved:?}"
            );
        }
    }

    /// The frame a layer was copied from, and a copied frame itself, take the ordinary
    /// paste: above the original, and a duplicate beside, not a nesting.
    #[test]
    fn a_frame_holding_the_copy_takes_the_ordinary_paste() {
        let F {
            mut app,
            ctx,
            a,
            b,
            r,
            ..
        } = fixture();
        app.session.selection.set_one(r);
        app.copy_selection(&ctx);
        app.session.selection.set_one(a);
        assert!(
            !app.paste_into_selected_frame(PASTE_OFFSET, true),
            "its own frame"
        );
        app.session.selection.set_one(b);
        app.copy_selection(&ctx);
        assert!(
            !app.paste_into_selected_frame(PASTE_OFFSET, true),
            "the frame itself"
        );
    }

    /// *Paste to replace* puts the copy where the target was — centred on it, in its
    /// slot, even with the original moved since the copy — and takes the target away,
    /// in one undo step.
    /// flip: `clip_box` answering the copy-time box → fails at "centred on the target".
    #[test]
    fn paste_to_replace_takes_the_targets_place() {
        let F {
            mut app, ctx, r, q, ..
        } = fixture();
        let root = app.session.doc.first_page();
        let slot = app
            .session
            .doc
            .get(root)
            .unwrap()
            .children()
            .iter()
            .position(|c| *c == q);
        app.session.selection.set_one(r);
        app.copy_selection(&ctx);
        // Moved after the copy: the aim must follow where the original is now.
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetTransform {
                    id: r,
                    transform: Affine::translate((60.0, 80.0)),
                }]))
        );
        app.session.selection.set_one(q);
        app.replace_with_clipboard();
        assert!(app.session.doc.get(q).is_none(), "the target is gone");
        let copy = app
            .session
            .selection
            .single()
            .expect("the copy is selected");
        assert_eq!(app.session.doc.get(copy).unwrap().parent(), Some(root));
        assert_eq!(
            app.session
                .doc
                .get(root)
                .unwrap()
                .children()
                .iter()
                .position(|c| *c == copy),
            slot,
            "in its slot"
        );
        let c = centre(&app, copy);
        assert!(
            (c - Point::new(1020.0, 1020.0)).hypot() < 1e-6,
            "centred on the target: {c:?}"
        );
        app.undo();
        assert!(app.session.doc.get(q).is_some() && app.session.doc.get(copy).is_none());
    }

    /// A paste onto a list's row copy is refused, in the app's words: the next
    /// regeneration would remake the copy without what landed in it.
    /// flip: `commit_inner` without its `copy_touched` refusal → fails at
    /// "nothing landed".
    #[test]
    fn a_paste_onto_a_list_copy_is_refused() {
        let ctx = crate::theme::test_context();
        let (mut app, inst, _, row) = crate::panels::list_tests::a_list(&ctx);
        let text = crate::panels::list_tests::text_in(&app, inst);
        app.session.selection.set_one(text);
        app.copy_selection(&ctx);
        app.session.selection.set_one(row);
        let before = app.session.doc.get(row).unwrap().children().len();
        app.paste_into_selected_frame(PASTE_OFFSET, true);
        assert_eq!(
            app.session.doc.get(row).unwrap().children().len(),
            before,
            "nothing landed"
        );
        assert_eq!(app.session.status().text, mastik_core::list::COPY_WORDS);
    }
}
