//! The per-document state the app holds beside the session, grouped by how long it
//! lives.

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
        assert!(app.vision.is_some(), "fixture: vision on");
        app.reset_transient_state();
        assert!(app.vision.is_none(), "vision");

        app.toggle_contrast();
        app.drag = crate::gesture::Drag::Pan;
        app.pen = Some(crate::gesture::PenState {
            parent: page,
            parent_world: mastik_core::kurbo::Affine::IDENTITY,
            anchors: vec![crate::gesture::PenAnchor::corner(
                mastik_core::kurbo::Point::ZERO,
            )],
            shaping: false,
            editing: None,
        });
        app.pencil_last = Some((id, mastik_core::Stroke::default()));
        app.session.selection.set_one(id);
        let _ = app.builder_faces();
        app.text = Some(crate::gesture::TextSession {
            id,
            editor: mastik_core::TextEdit::new("Hello there", parts),
            original,
            created: false,
            blink: Default::default(),
        });
        app.mode = crate::input::Mode::TextInsert;
        app.name_edit = Some(crate::ui::Draft::new(&ctx, id, "n".into()));
        app.desc_edit = Some(crate::ui::Draft::new(&ctx, id, "d".into()));
        app.link_edit = Some(crate::ui::Draft::new(&ctx, id, "l".into()));
        app.href_edit = Some(crate::ui::Draft::new(&ctx, id, "h".into()));
        app.layers.collapsed.insert(id);
        app.layers.filter = Some("f".into());
        app.pages = crate::pages::PagesState::showing(page);
        app.picker = Some(crate::panels::Picker::new(
            id,
            crate::panels::PaintSlot::Fill(0),
            egui::pos2(500.0, 300.0),
        ));
        app.asset_panel = Some(Default::default());
        app.credits_open = true;
        app.kit_return = Some(("doc.mastik".into(), "Doc".into()));
        app.kits.making_local = Some(id);
        app.kits.used_open = true;
        app.kits.making_all_local = Some("Kit".into());
        app.kits.unsharing_kit = Some(None);
        app.versions.open = true;
        app.versions.compare = true;
        app.versions.pick = Some("v".into());
        app.paint_hex = Some((id, crate::panels::PaintSlot::Fill(0), "6D8".into()));
        app.guide_previews.push(mastik_core::Guide {
            id: mastik_core::GuideId(app.session.ids.mint()),
            axis: mastik_core::GuideAxis::Vertical,
            position: 1.0,
            color: None,
            owner: page,
        });
        let var = mastik_core::VarId(app.session.ids.mint());
        let mode = mastik_core::ModeId(app.session.ids.mint());
        app.var_cell_preview = Some((var, mode, mastik_core::peniko::Color::WHITE));
        app.per_corner_radius.insert(id);
        app.corner_smoothing_open.insert(id);
        assert!(
            app.contrast.is_some() && app.builder_cache.is_some(),
            "fixture: the contrast check on and the faces found"
        );

        app.reset_transient_state();

        assert!(matches!(app.drag, crate::gesture::Drag::None), "drag");
        assert!(app.contrast.is_none(), "contrast");
        assert!(app.pen.is_none(), "pen");
        assert!(app.pencil_last.is_none(), "pencil_last");
        assert!(app.builder_cache.is_none(), "builder_cache");
        assert!(app.text.is_none(), "text");
        assert!(matches!(app.mode, crate::input::Mode::Normal), "mode");
        assert!(app.name_edit.is_none(), "name_edit");
        assert!(app.desc_edit.is_none(), "desc_edit");
        assert!(app.link_edit.is_none(), "link_edit");
        assert!(app.href_edit.is_none(), "href_edit");
        assert!(app.layers.collapsed.iter().next().is_none(), "collapsed");
        assert!(app.layers.filter.is_none(), "filter");
        assert!(app.pages.shown.is_none(), "pages");
        assert!(app.picker.is_none(), "picker");
        assert!(app.asset_panel.is_none(), "asset_panel");
        assert!(!app.credits_open, "credits_open");
        assert!(app.kit_return.is_none(), "kit_return");
        assert!(app.kits.making_local.is_none(), "making_local");
        assert!(!app.kits.used_open, "used_open");
        assert!(app.kits.making_all_local.is_none(), "making_all_local");
        assert!(app.kits.unsharing_kit.is_none(), "unsharing_kit");
        assert!(!app.versions.open, "versions.open");
        assert!(!app.versions.compare, "versions.compare");
        assert!(app.versions.pick.is_none(), "versions.pick");
        assert!(app.paint_hex.is_none(), "paint_hex");
        assert!(app.guide_previews.is_empty(), "guide_previews");
        assert!(app.var_cell_preview.is_none(), "var_cell_preview");
        assert!(app.per_corner_radius.is_empty(), "per_corner_radius");
        assert!(
            app.corner_smoothing_open.is_empty(),
            "corner_smoothing_open"
        );
    }
}
