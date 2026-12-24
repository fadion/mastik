//! A person's steps across several features, each ending in what they would check.
//! A rule of one feature is tested beside it; these are for what two of them do to
//! each other.

use super::Driver;
use crate::app::View;
use mastik_core::kurbo::{Point, Rect};
use mastik_core::{NodeId, NodeKind};

fn bounds(d: &Driver, id: NodeId) -> Rect {
    let bounds = d.app.session.resolved.world_bounds(id);
    bounds.expect("the layer is on the page")
}

/// Draw a rectangle, which is then the selection.
fn draw_a_rect(d: &mut Driver, from: (f64, f64), to: (f64, f64)) -> NodeId {
    d.key("R");
    d.drag_world(from.into(), to.into());
    let id = d.app.session.selection.single();
    id.expect("the drawn rectangle is selected")
}

fn steps(d: &Driver) -> usize {
    d.app.session.history.done().count()
}

/// The `.mastik` files in the library's own folder, by name.
fn files(d: &Driver) -> Vec<String> {
    let all = std::fs::read_dir(&d.root).expect("the library").flatten();
    let mut names: Vec<String> = all
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".mastik"))
        .collect();
    names.sort();
    names
}

/// The open document's file.
fn on_disk(d: &Driver) -> Vec<u8> {
    let path = d
        .app
        .session
        .path
        .as_deref()
        .expect("the document is filed");
    std::fs::read(path).expect("its file reads")
}

/// The words of the page's one text layer.
fn words(d: &Driver) -> String {
    let [id] = d.layers_named("Text 1")[..] else {
        panic!("one text layer");
    };
    match d.app.session.doc.get(id).expect("the text").kind() {
        NodeKind::Text { content, .. } => content.clone(),
        other => panic!("a text, not {other:?}"),
    }
}

/// Drawing, sizing, copying, deleting and grouping each undo with `Ctrl+Z` to the
/// first document, byte for byte, and redo to the last.
/// flip: `MastikApp::undo` refusing the last step left → fails at "the first".
#[test]
fn every_edit_undoes_and_redoes() {
    let mut d = Driver::new("undo");
    let first = d.bytes();
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    d.fill("W", "140");
    d.key("O");
    d.drag_world(Point::new(300.0, 40.0), Point::new(360.0, 100.0));
    d.key("Ctrl+D");
    d.key("ArrowRight");
    d.key("Shift+ArrowDown");
    d.key("Delete");
    d.key("Ctrl+A");
    d.key("Ctrl+G");
    let last = d.bytes();
    let made = steps(&d);
    assert!(made >= 7, "each edit is a step: {made}");

    for _ in 0..made {
        d.key("Ctrl+Z");
    }
    assert!(d.bytes() == first, "the first document is back");
    for _ in 0..made {
        d.key("Ctrl+Shift+Z");
    }
    assert!(d.bytes() == last, "the last document is back");
}

/// A saved document closed and opened from the library is the one that was saved,
/// with nothing to save and its edits still there to undo.
#[test]
fn a_saved_document_reopens_from_the_library() {
    let mut d = Driver::new("reopen");
    let rects = |d: &Driver| d.layers_named("Rectangle 2").len();
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    d.key("Ctrl+S");
    let saved = d.bytes();
    assert!(on_disk(&d) == saved, "the file is the document");
    d.key("Ctrl+W");
    assert_eq!(d.app.view, View::Dashboard, "its last tab closed");

    d.click("All files");
    let card = d.control("Untitled").unwrap();
    d.double_click_at(card.at);
    // Its tab comes forward at once; the document when a worker has read it.
    d.wait_for("the document to open", |d| d.app.tabs.active.is_some());
    assert_eq!(d.app.view, View::Editor);
    assert!(d.bytes() == saved, "the document as saved");
    assert!(!d.app.session.is_dirty());
    assert_eq!((steps(&d), rects(&d)), (1, 1), "its history came back too");
    d.key("Ctrl+Z");
    assert_eq!((steps(&d), rects(&d)), (0, 0));
}

/// Closing the window over unsaved work asks, and each answer does what it says:
/// *Cancel* stays, *Discard* leaves the file, *Save and close* writes the work.
/// flip: `handle_close_request` never cancelling the close → fails at "it asks".
#[test]
fn closing_with_unsaved_work_asks_and_does_as_told() {
    let edited = || {
        let mut d = Driver::new("close");
        d.key("Ctrl+S");
        let before = on_disk(&d);
        draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
        d.close_window();
        assert!(!d.closed && d.shows("Unsaved changes"), "it asks");
        (d, before)
    };

    let (mut d, before) = edited();
    d.click("Cancel");
    assert!(!d.closed && !d.shows("Unsaved changes"), "the window stays");
    assert!(d.app.session.is_dirty() && on_disk(&d) == before);
    // Asked again, and saved this time.
    d.close_window();
    d.click("Save and close");
    assert!(d.closed, "saved, the window goes");
    assert!(on_disk(&d) == d.bytes(), "with the work in the file");

    let (mut d, before) = edited();
    let path = d.app.session.path.clone().expect("filed");
    d.click("Discard");
    assert!(d.closed, "discarded, the window goes");
    let after = std::fs::read(path).expect("the file stays");
    assert!(after == before, "without the work");
}

/// Nothing to save, nothing to ask.
#[test]
fn closing_with_nothing_unsaved_just_closes() {
    let mut d = Driver::new("close-clean");
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    d.key("Ctrl+S");
    d.close_window();
    assert!(d.closed);
}

/// Work lost to a crash is offered at the next launch and comes back whole.
#[test]
fn a_crash_gives_the_work_back() {
    let mut d = Driver::new("crash");
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    let work = d.bytes();
    d.wait_for("a snapshot", |d| {
        d.app.recovery.at == Some(d.app.session.revision())
    });
    d.crash();
    assert!(d.shows("Recover unsaved work?"), "{}", d.describe());
    d.click("Recover");
    assert_eq!(d.app.view, View::Editor);
    assert!(d.bytes() == work, "the work as it was");
    assert!(d.app.session.is_dirty(), "and still to be saved");
}

/// Text being typed is kept when another tab comes forward, as one step in its own
/// document, and the other document never gets it.
#[test]
fn text_being_typed_survives_a_tab_switch() {
    let mut d = Driver::new("text-tabs");
    let first = d.bytes();
    d.key("T");
    let end = d.on_canvas(Point::new(290.0, 460.0));
    d.click_at(end);
    d.type_text(" rocks");
    let text_tab = d.app.front_tab();

    // The tab strip's `+`; the other is the Pages pane's.
    let plus = d.seen().named("icon:plus")[0].at;
    d.click_at(plus);
    d.wait_for("a new tab", |d| d.app.front_tab() != text_tab);
    assert!(!String::from_utf8_lossy(&d.bytes()).contains("rocks"));

    d.key("Ctrl+Shift+Tab");
    assert_eq!(d.app.front_tab(), text_tab);
    assert_eq!(words(&d), "Mastik rocks");
    assert_eq!(steps(&d), 1);
    d.key("Ctrl+Z");
    assert!(d.bytes() == first, "one undo takes the typing back");
}

/// An instance follows its main until it is given a value of its own, keeps that
/// one through the main's next edit, and *Reset all* gives it the main's back.
#[test]
fn an_instance_follows_its_main_but_for_its_own_values() {
    let mut d = Driver::new("component");
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    d.key("Ctrl+Alt+K");
    d.key("Ctrl+D");
    d.fill("X", "300");
    let [main, copy] = d.layers_named("Rectangle 2")[..] else {
        panic!("the main's rectangle and its copy");
    };
    let resize = |d: &mut Driver, id: NodeId, height: &str| {
        d.app.session.selection.set(vec![id]);
        d.settle();
        d.fill("H", height);
    };
    let heights = |d: &Driver| (bounds(d, main).height(), bounds(d, copy).height());

    resize(&mut d, main, "60");
    assert_eq!(heights(&d), (60.0, 60.0), "the copy follows");
    resize(&mut d, copy, "50");
    resize(&mut d, main, "70");
    assert_eq!(heights(&d), (70.0, 50.0), "but keeps its own height");

    let instance = d.app.session.doc.get(copy).and_then(|n| n.parent());
    d.app
        .session
        .selection
        .set(vec![instance.expect("its root")]);
    d.settle();
    d.click("Reset all");
    assert_eq!(heights(&d), (70.0, 70.0), "until it is reset");
    assert_eq!(d.check_document(), Ok(()));
}

/// Layers copied in one document paste into another, whose own undo takes them out.
#[test]
fn layers_copy_from_one_document_to_another() {
    let mut d = Driver::new("copy");
    let from = draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    let source = d.bytes();
    d.key("Ctrl+C");
    d.key("Ctrl+N");
    d.wait_for("the new document", |d| {
        d.app.session.doc.get(from).is_none()
    });
    let empty = d.bytes();
    d.key("Ctrl+V");
    let [pasted] = d.app.session.selection.ids()[..] else {
        panic!("the pasted layer is selected\n{}", d.describe());
    };
    assert_eq!(
        bounds(&d, pasted).size(),
        Rect::new(20.0, 20.0, 120.0, 100.0).size()
    );
    d.key("Ctrl+Z");
    assert!(d.bytes() == empty, "out again");
    d.key("Ctrl+Shift+Tab");
    assert!(d.bytes() == source, "and the first document untouched");
}

/// An SVG placed through the dialog lands as layers, and exporting it through the
/// panel's button writes a picture of them.
#[test]
fn a_placed_svg_exports() {
    use crate::platform::file_dialog::answer;
    let mut d = Driver::new("svg");
    let (svg, out) = (d.root.join("badge.svg"), d.root.join("out.png"));
    let badge = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 30"><rect width="40" height="30" fill="#ff0000"/></svg>"##;
    std::fs::write(&svg, badge).unwrap();
    d.app.session.selection.clear();
    let before = d.bytes();
    answer(vec![svg]);
    d.key("Ctrl+Shift+K");
    d.wait_for("the import", |d| {
        d.bytes() != before && !d.app.session.selection.ids().is_empty()
    });
    let placed = d.app.session.selection.single().expect("one layer");
    assert_eq!(
        bounds(&d, placed).size(),
        Rect::new(0.0, 0.0, 40.0, 30.0).size()
    );

    // The Export card is the inspector's last, its `+` the last on screen.
    let inspector = d.on_screen_inspector();
    d.scroll(inspector, eframe::egui::vec2(0.0, -4000.0));
    let plus = d.seen().named("icon:plus").pop().expect("Export's +");
    d.click_at(plus.at);
    d.scroll(inspector, eframe::egui::vec2(0.0, -4000.0));
    let name = d.app.session.doc.get(placed).unwrap().name().to_owned();
    answer(vec![out.clone()]);
    d.click(&format!("Export {name}"));
    let wrote = out.clone();
    d.wait_for("the export", move |_| {
        image::image_dimensions(&wrote).is_ok()
    });
    let picture = image::open(&out).expect("a picture").to_rgba8();
    assert_eq!(picture.dimensions(), (40, 30));
    assert_eq!(picture.get_pixel(20, 15).0, [255, 0, 0, 255]);
}

/// A deleted file goes to the trash and comes back from it with what it held.
#[test]
fn a_deleted_file_comes_back_from_the_trash() {
    let mut d = Driver::new("trash");
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    d.key("Ctrl+S");
    let held = on_disk(&d);
    let name = files(&d);
    d.key("Ctrl+W");
    d.click("All files");
    let card = d.control("Untitled").unwrap();
    d.right_click_at(card.at);
    d.click("Delete");
    assert_eq!(files(&d), name, "nothing goes before the answer");
    d.click("Delete");
    assert!(files(&d).is_empty(), "in the trash");

    d.click("Trash");
    let card = d.control("Untitled").unwrap();
    d.right_click_at(card.at);
    d.click("Restore");
    assert_eq!(files(&d), name, "back in the library");
    let back = std::fs::read(d.root.join(&name[0])).unwrap();
    assert!(back == held, "with what it held");
}

/// A file changed by another program is never saved over unasked: *Reload* takes
/// its version, *Overwrite* keeps this one.
/// flip: `save_file` skipping `disk_changed` → fails at "it asks".
#[test]
fn a_file_changed_outside_is_not_saved_over_unasked() {
    for (answer, takes_theirs) in [("Reload", true), ("Overwrite", false)] {
        let mut d = Driver::new("clash");
        d.key("Ctrl+S");
        let path = d.app.session.path.clone().expect("filed");
        // Another program's save: this document with a layer less.
        let mut theirs = d.app.session.doc.clone();
        let gone = d.layers_named("Text 1")[0];
        let delete = mastik_core::Operation::DeleteNode { id: gone };
        let delete = mastik_core::Transaction(vec![delete]);
        theirs.apply(&delete).expect("the outside edit");
        let theirs = mastik_core::io::save(&theirs).unwrap();
        draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
        let ours = d.bytes();
        std::fs::write(&path, &theirs).unwrap();

        d.key("Ctrl+S");
        assert!(d.shows("Changed on disk"), "it asks\n{}", d.describe());
        assert!(on_disk(&d) == theirs, "and has written nothing");
        d.click(answer);
        let kept = if takes_theirs { &theirs } else { &ours };
        assert!(&d.bytes() == kept, "{answer}: the document");
        assert!(&on_disk(&d) == kept, "{answer}: the file");
    }
}

/// The palette finds a command by its name and runs it on the selection.
#[test]
fn the_palette_runs_a_command_on_the_selection() {
    let mut d = Driver::new("palette");
    let id = draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    d.key("Ctrl+K");
    d.type_text("rename");
    d.key("Escape");
    assert_eq!(steps(&d), 1, "Escape runs nothing");
    d.key("Ctrl+K");
    d.type_text("frame selection");
    d.key("Enter");
    let parent = d.app.session.doc.get(id).and_then(|n| n.parent());
    assert_eq!(
        parent,
        d.app.session.selection.single(),
        "the rectangle is in the new frame"
    );
    assert_eq!(steps(&d), 2);
}
