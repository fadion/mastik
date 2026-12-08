//! The per-document state the app holds beside the session, grouped by how long it
//! lives.

use mastik_core::{Guide, NodeId};
use std::collections::HashSet;

/// What names the document in front and goes when it leaves: a fresh open, a reload
/// and a tab switch all start it over ([`MastikApp::reset_transient_state`]).
///
/// [`MastikApp::reset_transient_state`]: super::MastikApp::reset_transient_state
#[derive(Default)]
pub(crate) struct DocTransient {
    /// Explicit editing mode — every keystroke routes through it (§9.3).
    pub(crate) mode: crate::input::Mode,
    /// The pointer gesture in progress on the canvas.
    pub(crate) drag: crate::gesture::Drag,
    /// The detached colour picker, when one is open.
    pub(crate) picker: Option<crate::panels::Picker>,
    /// In-progress pen path (world-space anchor points), or `None`.
    pub(crate) pen: Option<crate::gesture::PenState>,
    /// The text node currently being edited in-canvas.
    pub(crate) text: Option<crate::gesture::TextSession>,
    /// The Pages section's own state (`crate::pages`): the row being renamed or
    /// dragged, and the page the frame last showed.
    pub(crate) pages: crate::pages::PagesState,
    /// The copy an Alt-drag is carrying, prepared once when Alt went down.
    pub(crate) alt_clone: Option<crate::canvas::AltClone>,
    /// In-progress name edit on a card head; commits once, on defocus.
    pub(crate) name_edit: Option<crate::ui::Draft<NodeId>>,
    /// In-progress description edit on a component card; commits once, on defocus.
    pub(crate) desc_edit: Option<crate::ui::Draft<NodeId>>,
    /// In-progress documentation link edit on a component card, kept past a
    /// refused commit.
    pub(crate) link_edit: Option<crate::ui::Draft<NodeId, mastik_core::LinkRefusal>>,
    /// In-progress link address edit on the identity card, kept past a refused
    /// commit.
    pub(crate) href_edit: Option<crate::ui::Draft<NodeId>>,
    /// In-progress annotation edit in the identity card; commits once, on defocus.
    pub(crate) annotation_edit: Option<crate::ui::Draft<NodeId>>,
    /// The pencil stroke being dragged, or `None`.
    pub(crate) pencil: Option<crate::tools::pencil::PencilStroke>,
    /// The last pencil path drawn this session and the stroke it was drawn with,
    /// which the next one takes (`crate::tools::pencil`).
    pub(crate) pencil_last: Option<(NodeId, mastik_core::Stroke)>,
    /// The shape builder's drag in flight, or `None` (`crate::tools::shape_builder`).
    pub(crate) builder: Option<crate::tools::shape_builder::BuilderDrag>,
    /// The faces the shape builder last found, and for which selection and revision.
    pub(crate) builder_cache: Option<crate::tools::shape_builder::Faces>,
    /// Rects whose Appearance panel shows the four per-corner radius fields; view state.
    pub(crate) per_corner_radius: HashSet<NodeId>,
    /// Rects whose Appearance panel shows the corner smoothing field; view state. Never
    /// shares a rect with `per_corner_radius`: opening either closes the other.
    pub(crate) corner_smoothing_open: HashSet<NodeId>,
    /// A paint row's hex field mid-edit, so a colour can be typed or pasted without
    /// being reparsed and recommitted on every keystroke.
    pub(crate) paint_hex: Option<(NodeId, crate::panels::PaintSlot, String)>,
    /// The guides being edited from the inspector, as whole guides: the preview half of
    /// the valve for state the renderer never sees (`MastikApp::shown_guide`). A list,
    /// because an edit reaches every selected guide.
    pub(crate) guide_previews: Vec<Guide>,
    /// The colour a picker drag is previewing for a variable's cell, and which cell:
    /// [`Self::guide_previews`]' twin for the table. Dropped by the picker whenever no
    /// button is held, so it cannot outlive its gesture.
    pub(crate) var_cell_preview: Option<(
        mastik_core::VarId,
        mastik_core::ModeId,
        mastik_core::peniko::Color,
    )>,
    /// Whether the Credits card is open (`panels::credit`).
    pub(crate) credits_open: bool,
    /// The floating assets browser, while it is open.
    pub(crate) asset_panel: Option<crate::assets::panel::Panel>,
    /// The document *Go to main in the kit* came from, and its name — the kit's top bar
    /// links back to it until the user leaves the kit. *Go to main in the kit* sets it
    /// again after the open that cleared it; a tab switch carries it with the tab, and
    /// a reload in place keeps it.
    pub(crate) kit_return: Option<(std::path::PathBuf, String)>,
    /// *Tools ▸ Check contrast*, while it is on (`modes/contrast.rs`). View state: a
    /// document opens with it off.
    pub(crate) contrast: Option<crate::modes::contrast::Contrast>,
    /// *Tools ▸ Simulate vision*, while it is on (`modes/vision.rs`). View
    /// state, as the contrast check is.
    pub(crate) vision: Option<crate::modes::vision::Vision>,
}

#[cfg(test)]
mod reset_tests {
    //! The case list is hand-written: a field `reset_transient_state` gains needs a
    //! line here. `alt_clone`, `pencil` and `builder` are left out, as only their own
    //! gestures can build one.

    use crate::app::MastikApp;
    use mastik_core::{NodeKind, Operation, Transaction};

    /// A text layer on the page in front, for the text session to edit.
    fn text_layer(app: &mut MastikApp) -> mastik_core::NodeId {
        let s = &mut app.session;
        let id = s.ids.mint();
        let parent = s.page;
        assert!(s.commit(Transaction(vec![Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind: NodeKind::Text {
                content: "Hello".into(),
                style: Box::new(mastik_core::TextStyle {
                    font_family: "Inter".into(),
                    font_size: 20.0,
                    ..Default::default()
                }),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }])));
        id
    }

    /// Every field `reset_transient_state` clears, set to something else, is back to
    /// its default after it.
    /// flip: `reset_transient_state` without its `paint_hex` line → fails at
    /// "paint_hex".
    #[test]
    fn the_reset_clears_every_field_it_owns() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let page = app.session.page;
        let id = text_layer(&mut app);
        let parts = {
            let node = app.session.doc.get(id).expect("fixture: the text layer");
            mastik_core::TextParts::of(node.kind()).expect("fixture: a text")
        };
        let original = (
            "Hello".to_owned(),
            parts.spans.clone(),
            parts.para_spans.clone(),
        );

        app.toggle_vision();
        assert!(app.doc_now.vision.is_some(), "fixture: vision on");
        app.reset_transient_state();
        assert!(app.doc_now.vision.is_none(), "vision");

        app.toggle_contrast();
        app.doc_now.drag = crate::gesture::Drag::Pan;
        app.doc_now.pen = Some(crate::gesture::PenState {
            parent: page,
            parent_world: mastik_core::kurbo::Affine::IDENTITY,
            anchors: vec![mastik_core::edit::PenAnchor::corner(
                mastik_core::kurbo::Point::ZERO,
            )],
            shaping: false,
            editing: None,
        });
        app.doc_now.pencil_last = Some((id, mastik_core::Stroke::default()));
        app.session.selection.set_one(id);
        let _ = app.builder_faces();
        app.doc_now.text = Some(crate::gesture::TextSession {
            id,
            editor: mastik_core::TextEdit::new("Hello there", parts),
            original,
            created: false,
            blink: Default::default(),
        });
        app.doc_now.mode = crate::input::Mode::TextInsert;
        app.doc_now.name_edit = Some(crate::ui::Draft::new(&ctx, id, "n".into()));
        app.doc_now.desc_edit = Some(crate::ui::Draft::new(&ctx, id, "d".into()));
        app.doc_now.link_edit = Some(crate::ui::Draft::new(&ctx, id, "l".into()));
        app.doc_now.href_edit = Some(crate::ui::Draft::new(&ctx, id, "h".into()));
        app.doc_now.annotation_edit = Some(crate::ui::Draft::new(&ctx, id, "a".into()));
        app.layers.collapsed.insert(id);
        app.layers.filter = Some("f".into());
        app.doc_now.pages = crate::pages::PagesState::showing(page);
        app.doc_now.picker = Some(crate::panels::Picker::new(
            id,
            crate::panels::PaintSlot::Fill(0),
            egui::pos2(500.0, 300.0),
        ));
        app.doc_now.asset_panel = Some(Default::default());
        app.doc_now.credits_open = true;
        app.doc_now.kit_return = Some(("doc.mastik".into(), "Doc".into()));
        app.modals.making_local = Some(id);
        app.modals.kits_used = true;
        app.modals.making_all_local = Some("Kit".into());
        app.modals.unsharing_kit = Some(None);
        app.modals.versions = true;
        app.versions.compare = true;
        app.versions.pick = Some("v".into());
        app.doc_now.paint_hex = Some((id, crate::panels::PaintSlot::Fill(0), "6D8".into()));
        app.doc_now.guide_previews.push(mastik_core::Guide {
            id: mastik_core::GuideId(app.session.ids.mint()),
            axis: mastik_core::GuideAxis::Vertical,
            position: 1.0,
            color: None,
            owner: page,
        });
        let var = mastik_core::VarId(app.session.ids.mint());
        let mode = mastik_core::ModeId(app.session.ids.mint());
        app.doc_now.var_cell_preview = Some((var, mode, mastik_core::peniko::Color::WHITE));
        app.doc_now.per_corner_radius.insert(id);
        app.doc_now.corner_smoothing_open.insert(id);
        assert!(
            app.doc_now.contrast.is_some() && app.doc_now.builder_cache.is_some(),
            "fixture: the contrast check on and the faces found"
        );

        app.reset_transient_state();

        assert!(
            matches!(app.doc_now.drag, crate::gesture::Drag::None),
            "drag"
        );
        assert!(app.doc_now.contrast.is_none(), "contrast");
        assert!(app.doc_now.pen.is_none(), "pen");
        assert!(app.doc_now.pencil_last.is_none(), "pencil_last");
        assert!(app.doc_now.builder_cache.is_none(), "builder_cache");
        assert!(app.doc_now.text.is_none(), "text");
        assert!(
            matches!(app.doc_now.mode, crate::input::Mode::Normal),
            "mode"
        );
        assert!(app.doc_now.name_edit.is_none(), "name_edit");
        assert!(app.doc_now.desc_edit.is_none(), "desc_edit");
        assert!(app.doc_now.link_edit.is_none(), "link_edit");
        assert!(app.doc_now.href_edit.is_none(), "href_edit");
        assert!(app.doc_now.annotation_edit.is_none(), "annotation_edit");
        assert!(app.layers.collapsed.iter().next().is_none(), "collapsed");
        assert!(app.layers.filter.is_none(), "filter");
        assert!(app.doc_now.pages.shown.is_none(), "pages");
        assert!(app.doc_now.picker.is_none(), "picker");
        assert!(app.doc_now.asset_panel.is_none(), "asset_panel");
        assert!(!app.doc_now.credits_open, "credits_open");
        assert!(app.doc_now.kit_return.is_none(), "kit_return");
        assert!(app.modals.making_local.is_none(), "making_local");
        assert!(!app.modals.kits_used, "used_open");
        assert!(app.modals.making_all_local.is_none(), "making_all_local");
        assert!(app.modals.unsharing_kit.is_none(), "unsharing_kit");
        assert!(!app.modals.versions, "versions.open");
        assert!(!app.versions.compare, "versions.compare");
        assert!(app.versions.pick.is_none(), "versions.pick");
        assert!(app.doc_now.paint_hex.is_none(), "paint_hex");
        assert!(app.doc_now.guide_previews.is_empty(), "guide_previews");
        assert!(app.doc_now.var_cell_preview.is_none(), "var_cell_preview");
        assert!(
            app.doc_now.per_corner_radius.is_empty(),
            "per_corner_radius"
        );
        assert!(
            app.doc_now.corner_smoothing_open.is_empty(),
            "corner_smoothing_open"
        );
    }
}
