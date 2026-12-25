//! A person's steps across several features, each ending in what they would check.
//! A rule of one feature is tested beside it; these are for what two of them do to
//! each other.

use super::Driver;
use crate::app::View;
use eframe::egui::{pos2, vec2};
use mastik_core::kurbo::{Point, Rect};
use mastik_core::{Document, NodeId, NodeKind};
use std::path::Path;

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

/// The library's documents by their path in it, a project's under its folder. Not
/// the versions, trash and snapshots, whose folders start with a dot.
fn files(d: &Driver) -> Vec<String> {
    let (mut names, mut open) = (Vec::new(), vec![String::new()]);
    while let Some(folder) = open.pop() {
        let all = std::fs::read_dir(d.root.join(&folder)).expect("a folder");
        for entry in all.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            } else if entry.path().is_dir() {
                open.push(format!("{folder}{name}/"));
            } else if name.ends_with(".mastik") {
                names.push(format!("{folder}{name}"));
            }
        }
    }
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

/// Select `id` and export it with the Export card's button.
fn export(d: &mut Driver, id: NodeId) -> image::RgbaImage {
    let out = d.root.join("out.png");
    d.app.session.selection.set(vec![id]);
    d.settle();
    let name = d.app.session.doc.get(id).unwrap().name().to_owned();
    let button = format!("Export {name}");
    let inspector = d.on_screen_inspector();
    d.scroll(inspector, vec2(0.0, -4000.0));
    // Exported before, the layer has kept its export row.
    if d.control(&button).is_err() {
        // The Export card is the inspector's last, its `+` the last on screen.
        let plus = d.seen().named("icon:plus").pop().expect("Export's +");
        d.click_at(plus.at);
        d.scroll(inspector, vec2(0.0, -4000.0));
    }
    let _ = std::fs::remove_file(&out);
    crate::platform::file_dialog::answer(vec![out.clone()]);
    d.click(&button);
    let wrote = out.clone();
    d.wait_for("the export", move |_| {
        image::image_dimensions(&wrote).is_ok()
    });
    image::open(&out).expect("a picture").to_rgba8()
}

/// Start a new document in a tab of its own, and wait for it.
fn new_document(d: &mut Driver) {
    let was = d.app.front_tab();
    d.key("Ctrl+N");
    d.wait_for("the new document", |d| d.app.front_tab() != was);
}

fn read(path: &Path) -> Document {
    let bytes = std::fs::read(path).expect("the file reads");
    mastik_core::io::load(&bytes).expect("the file opens")
}

/// How many layers of `path`'s document are called `name`.
fn held(path: &Path, name: &str) -> usize {
    let doc = read(path);
    let nodes = doc.node_ids().filter_map(|id| doc.get(id));
    nodes.filter(|n| n.name() == name).count()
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
/// flip: `handle_close_request` never cancelling the close → fails at "it asks";
/// the window's *Discard* leaving the work counted unsaved → at "discarded, the
/// window goes".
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
    let tool = d.app.tool;
    d.type_text(" rocks");
    assert_eq!(d.app.tool, tool, "typing R picks no tool");
    let text_tab = d.app.front_tab();

    // The tab strip's `+`; the other is the Pages pane's.
    let plus = d.seen().named("icon:plus")[0].at;
    d.click_at(plus);
    d.wait_for("a new tab", |d| d.app.front_tab() != text_tab);
    assert!(!String::from_utf8_lossy(&d.bytes()).contains("rocks"));

    d.step_tab(true);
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
    d.step_tab(true);
    assert!(d.bytes() == source, "and the first document untouched");
}

/// An SVG placed through the dialog lands as layers, and exporting it through the
/// panel's button writes a picture of them.
#[test]
fn a_placed_svg_exports() {
    use crate::platform::file_dialog::answer;
    let mut d = Driver::new("svg");
    let svg = d.root.join("badge.svg");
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

    let picture = export(&mut d, placed);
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
    let tool = d.app.tool;
    d.type_text("rename");
    assert_eq!(d.app.tool, tool, "typing R picks no tool");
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

/// An edit made while an autosave is being written is neither marked saved nor
/// lost: the next autosave writes it, and the file reopens with both.
/// flip: `EditorSession::finish_save` not asking which revision landed → fails at
/// "still to be saved".
#[test]
fn an_edit_during_an_autosave_is_saved_by_the_next() {
    let mut d = Driver::new("autosave");
    d.key("Ctrl+S");
    let path = d.app.session.path.clone().expect("filed");
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    d.autosave();
    assert!(d.app.session.is_saving(), "fixture: a write is under way");
    // Between two frames, so before the app can hear that the write landed.
    let ctx = d.ctx.clone();
    d.app.dispatch(&ctx, crate::input::Action::Duplicate);
    d.wait_for("the first write", |d| !d.app.session.is_saving());
    assert!(d.app.session.is_dirty(), "the copy is still to be saved");
    assert_eq!(
        held(&path, "Rectangle 2"),
        1,
        "the file has what was handed"
    );

    d.autosave();
    d.wait_for("the second write", |d| !d.app.session.is_saving());
    assert!(!d.app.session.is_dirty());
    let work = d.bytes();
    assert!(on_disk(&d) == work, "the file is the document");
    d.close_window();
    assert!(d.closed, "with nothing to ask");
    d.crash();
    d.open(&path);
    assert!(d.bytes() == work, "and opens as it was");
}

/// An older version is compared without being editable, restored, and the newer
/// one is then a version to go back to; the file holds what was restored last.
/// flip: `restore_version` pinning no version of what it replaces → fails at the
/// click on "Page 1 +1", which the history does not list.
#[test]
fn an_older_version_comes_back_and_so_does_the_newer() {
    let mut d = Driver::new("versions");
    let layers = |d: &Driver| {
        let count = |name| d.layers_named(name).len();
        (count("Rectangle 2"), count("Rectangle 3"))
    };
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    d.key("Ctrl+S");
    // Left unsaved, so restoring is what has to keep it.
    draw_a_rect(&mut d, (300.0, 20.0), (400.0, 100.0));
    let newer = d.bytes();

    let first = "First version · 1 page, 5 layers";
    d.command("version history");
    // A row says what its version changed once the version has been read.
    d.click_when_there(first);
    d.click_nth("icon:git-diff", 0);
    assert!(d.app.session.compare.is_some(), "comparing");
    d.key("Ctrl+A");
    d.key("Delete");
    d.key("Escape");
    assert!(d.app.session.compare.is_none(), "Escape leaves");
    assert!(d.bytes() == newer, "comparing changes nothing");

    d.command("version history");
    d.click_when_there(first);
    d.click("Restore");
    assert_eq!(layers(&d), (1, 0), "the older one is back");
    d.command("version history");
    d.click_when_there("Page 1 +1");
    d.click("Restore");
    assert_eq!(layers(&d), (1, 1), "the newer one is kept");
    assert!(!d.app.session.is_dirty());
    let path = d.app.session.path.clone().expect("filed");
    assert_eq!(held(&path, "Rectangle 3"), 1, "and is what the file holds");
    assert_eq!(d.check_document(), Ok(()));
}

/// A kit's update reaches a document that uses it, which keeps the value it gave
/// its instance; one undo takes the whole update back.
/// flip: `accept_kit_updates_holding` committing no transaction → fails at "the
/// update's place".
#[test]
fn a_kit_update_keeps_the_instances_own_values() {
    let mut d = Driver::new("kit");
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    d.key("Ctrl+Alt+K");
    d.key("Ctrl+S");
    d.command("make this a kit");
    d.key("Ctrl+Alt+P");
    d.click("Publish 1 component");

    new_document(&mut d);
    d.key("Shift+I");
    d.click_when_there("1 component");
    // The tile, on the picker's own ground: a tile can be dragged out.
    let tile = |d: &Driver| {
        let named = d.seen().named("Frame 1").into_iter();
        named.filter(|c| c.drags).map(|c| c.at).next()
    };
    d.wait_for("the kit's tile", |d| tile(d).is_some());
    let at = tile(&d).expect("waited for");
    d.click_at(at);
    d.wait_for("the instance", |d| {
        !d.layers_named("Rectangle 2").is_empty()
    });
    d.key("Escape");
    let set = |d: &mut Driver, label: &str, to: &str| {
        let ids = d.layers_named("Rectangle 2");
        assert_eq!(ids.len(), 1, "one rectangle here");
        d.app.session.selection.set(ids);
        d.settle();
        d.fill(label, to);
    };
    // Its place in the component, and its width.
    let stands = |d: &Driver| {
        let id = d.layers_named("Rectangle 2")[0];
        let frame = d.app.session.doc.get(id).and_then(|n| n.parent());
        let (own, frame) = (bounds(d, id), bounds(d, frame.expect("its component")));
        (own.x0 - frame.x0, own.width())
    };
    set(&mut d, "W", "60");
    assert_eq!(stands(&d), (0.0, 60.0));

    d.step_tab(true);
    set(&mut d, "X", "10");
    d.key("Ctrl+Alt+P");
    d.click("Publish");
    d.step_tab(false);
    assert_eq!(stands(&d), (0.0, 60.0), "nothing changes unasked");
    let before = d.bytes();
    // A kit's file is looked at again every so often.
    d.pass(crate::kits::updates::WATCH_EVERY + 1.0);
    d.settle();
    d.click_when_there("1 kit update");
    d.click_when_there("Accept all");
    assert_eq!(
        stands(&d),
        (10.0, 60.0),
        "the update's place, its own width"
    );
    assert_eq!(d.check_document(), Ok(()));
    d.key("Ctrl+Z");
    assert!(d.bytes() == before, "one undo takes the update back");
}

/// Two documents with unsaved work, the one behind never filed: the window asks
/// about both, and either saves both or, the unfiled one discarded by its tab,
/// keeps the other alone.
/// flip: `any_unsaved` asking of the document in front alone → fails at "it asks
/// of the one behind".
#[test]
fn each_unsaved_tab_is_answered_for() {
    for discard in [false, true] {
        let mut d = Driver::new("two-tabs");
        draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
        let unfiled = d.app.front_tab();
        new_document(&mut d);
        draw_a_rect(&mut d, (30.0, 30.0), (90.0, 90.0));
        d.close_window();
        let both = "2 documents have changes that have not been saved.";
        assert!(d.shows(both), "{}", d.describe());
        d.click("Cancel");
        if discard {
            d.step_tab(true);
            assert_eq!(d.app.front_tab(), unfiled);
            d.key("Ctrl+W");
            d.click("Discard");
            assert!(d.app.front_tab() != unfiled, "its tab goes");
            // Leaving its tab saved the filed one.
            d.close_window();
        } else {
            d.key("Ctrl+S");
            d.close_window();
            assert!(!d.closed, "it asks of the one behind");
            d.click("Save and close");
        }
        assert!(d.closed);
        // The starter's second rectangle, and the new document's first.
        let of = |name| {
            let all = files(&d).into_iter();
            all.map(|f| held(&d.root.join(f), name)).sum::<usize>()
        };
        let want = if discard { (1, 0) } else { (2, 1) };
        assert_eq!((of("Rectangle 1"), of("Rectangle 2")), want);
    }
}

/// A crash over two documents with unsaved work gives back both.
/// flip: `park_active` taking no snapshot → fails at "the one behind".
#[test]
fn a_crash_gives_back_every_tabs_work() {
    let mut d = Driver::new("crash-two");
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    // The first edit is snapshotted at once; one so soon after it waits for the
    // tab to be left.
    draw_a_rect(&mut d, (140.0, 20.0), (240.0, 100.0));
    assert!(
        d.app.recovery.at != Some(d.app.session.revision()),
        "fixture: the second is in no snapshot yet"
    );
    let behind = d.bytes();
    new_document(&mut d);
    draw_a_rect(&mut d, (30.0, 30.0), (90.0, 90.0));
    let front = d.bytes();
    d.wait_for("a snapshot", |d| {
        d.app.recovery.at == Some(d.app.session.revision())
    });
    d.crash();
    let mut back = Vec::new();
    while d.shows("Recover unsaved work?") {
        d.click("Recover");
        assert!(d.app.session.is_dirty(), "still to be saved");
        back.push(d.bytes());
        assert!(back.len() <= 2, "each is asked about once");
    }
    assert!(back.contains(&behind), "the one behind");
    assert!(back.contains(&front), "the one in front");
}

/// Edits made just before going to the library are in the snapshot a crash there
/// gives back, though no frame of the editor is drawn after them.
/// flip: `go_to_dashboard` leaving the snapshot as it is → fails at "both".
#[test]
fn a_crash_in_the_library_gives_back_the_last_edits() {
    let mut d = Driver::new("crash-library");
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    draw_a_rect(&mut d, (140.0, 20.0), (240.0, 100.0));
    assert!(
        d.app.recovery.at != Some(d.app.session.revision()),
        "fixture: the second is in no snapshot yet"
    );
    let left = d.bytes();
    d.key("Ctrl+O");
    d.crash();
    d.click("Recover");
    assert!(d.bytes() == left, "both");
}

/// An agent's edit to the document in front lands beside the text being typed,
/// and each is its own step to undo.
/// flip: `MastikApp::before_write` doing nothing → fails at "the typing is kept".
#[test]
fn an_agents_edit_and_the_typing_it_lands_on_both_stay() {
    use mastik_mcp::queue::Call;
    use serde_json::{Value, json};
    let mut d = Driver::new("agent-edit");
    d.key("Ctrl+S");
    let first = d.bytes();
    let path = d.app.session.path.clone().expect("filed");
    let mut engine = crate::mcp::Engine::default();
    let mut call = |d: &mut Driver, tool: &str, args: Value| {
        let (reply, _answer) = std::sync::mpsc::sync_channel(1);
        let out = engine.handle(&mut d.app, Call::new(1, None, tool, args, reply));
        assert!(!out.is_error, "{tool}: {:?}", out.content);
        d.settle();
    };
    call(&mut d, "use_document", json!({ "document": path }));

    d.key("T");
    let end = d.on_canvas(Point::new(290.0, 460.0));
    d.click_at(end);
    d.type_text(" rocks");
    let ellipse = d.layers_named("Ellipse 1")[0].to_wire();
    call(
        &mut d,
        "set_name",
        json!({ "node": ellipse, "name": "Moon" }),
    );
    assert_eq!(words(&d), "Mastik rocks", "the typing is kept");
    assert_eq!(d.layers_named("Moon").len(), 1);
    assert_eq!(steps(&d), 2);
    d.key("Escape");
    d.key("Ctrl+Z");
    assert_eq!(d.layers_named("Moon").len(), 0, "the agent's goes first");
    assert_eq!(words(&d), "Mastik rocks");
    d.key("Ctrl+Z");
    assert!(d.bytes() == first, "then the typing");
}

/// A colour variable draws and exports as its frame's mode has it, and deleting
/// it leaves its layers that colour.
/// flip: `detach_nodes_ops` resolving a fill for the page, in the default mode →
/// fails at "still red".
#[test]
fn a_variables_mode_is_exported_and_outlives_it() {
    let mut d = Driver::new("variables");
    let rect = draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    d.key("Shift+S");
    // After the tab strip's and the Pages pane's.
    d.click_nth("icon:plus", 2);
    d.click("Colour variable");
    d.type_text("brand");
    d.key("Enter");
    d.click_nth("icon:plus", 2);
    d.click("New mode");
    // The second mode's cell, then the hex field its picker opens lowest.
    d.click_nth("FFFFFF", 1);
    let hex = d.seen().named("FFFFFF").pop().expect("the picker's hex");
    d.click_at(hex.at);
    d.key("Ctrl+A");
    d.type_text("FF0000");
    d.key("Enter");
    for _ in 0..4 {
        d.key("Escape");
    }
    assert!(d.app.session.selection.ids().is_empty(), "Escape lets go");

    d.app.session.selection.set(vec![rect]);
    d.settle();
    let inspector = d.on_screen_inspector();
    d.scroll(inspector, vec2(0.0, -300.0));
    d.click("D9D9D9");
    d.key("Ctrl+A");
    d.type_text("--brand");
    d.key("Enter");
    let colour = |d: &mut Driver| export(d, rect).get_pixel(50, 40).0;
    assert_eq!(colour(&mut d), [255, 255, 255, 255], "the first mode's");

    let frame = d.layers_named("Frame 1");
    d.app.session.selection.set(frame);
    d.settle();
    d.scroll(inspector, vec2(0.0, 4000.0));
    d.click("Mode 1 · default icon:caret-down");
    d.click("Mode 2");
    assert_eq!(colour(&mut d), [255, 0, 0, 255], "the second mode's");

    let bound = d.bytes();
    d.key("Shift+S");
    // Its row in the table, left of the inspector's fill that uses it.
    let named = d.seen().named("brand").into_iter();
    let row = named.min_by(|a, b| a.at.x.total_cmp(&b.at.x));
    d.right_click_at(row.expect("its row").at);
    d.click("Delete");
    d.key("Escape");
    assert_eq!(colour(&mut d), [255, 0, 0, 255], "still red");
    assert_eq!(d.check_document(), Ok(()));
    for _ in 0..steps(&d) {
        if d.app.session.doc.variables().iter().count() == 0 {
            d.key("Ctrl+Z");
        }
    }
    assert!(
        d.bytes() == bound,
        "undo gives the variable and its use back"
    );
}

/// Two frames linked on the canvas play as linked, over the editor, and playing
/// leaves the document as it was.
/// flip: the player's card passing on no `PointerDown` → fails at "the click goes
/// there".
#[test]
fn a_prototype_plays_and_leaves_the_document_alone() {
    let mut d = Driver::new("prototype");
    new_document(&mut d);
    for x in [20.0, 300.0] {
        d.key("F");
        d.drag_world(Point::new(x, 20.0), Point::new(x + 200.0, 220.0));
    }
    draw_a_rect(&mut d, (40.0, 40.0), (200.0, 200.0));
    let frames = ["Frame 1", "Frame 2"].map(|name| d.layers_named(name)[0]);
    // Of the top bar's icons, the prototype one.
    d.click_nth("icon:prototype", 0);
    // From the dot on the rectangle's right edge onto the other frame.
    d.drag_world(Point::new(200.0, 120.0), Point::new(400.0, 120.0));
    assert!(d.shows("Linked to “Frame 2”"), "{}", d.describe());
    d.key("Escape");
    let (made, count) = (d.bytes(), steps(&d));

    d.click_nth("icon:play", 0);
    let screen = |d: &Driver| {
        let p = d.app.playing.as_ref();
        p.expect("playing").player.screen()
    };
    assert_eq!(screen(&d), frames[0]);
    // The screen stands between the player's title and its bar.
    let close = d.seen().named("icon:x").pop().expect("the player's ✕");
    let bar = d.control("icon:arrows-out").expect("Fullscreen");
    let controls = d.seen().controls;
    let title = controls
        .iter()
        .find(|c| c.rect.height() < 60.0 && c.rect != close.rect && c.rect.contains(close.at));
    let title = title.expect("its title").rect;
    let middle = title.max.y.midpoint(bar.rect.min.y);
    d.click_at(pos2(title.center().x, middle));
    // The link dissolves over 300 ms.
    d.pass(1.0);
    d.settle();
    assert_eq!(screen(&d), frames[1], "the click goes there");
    d.click_at(close.at);
    assert!(d.app.playing.is_none());
    assert!(d.bytes() == made && steps(&d) == count, "as it was");
    d.key("Ctrl+Z");
    assert_eq!(steps(&d), count - 1, "and the editor has the keys again");
}

/// A document open in a tab is moved to a project, renamed and duplicated from the
/// library; its tab goes on saving to the one file, and the copy stays as copied.
/// flip: `open_document_follows` leaving the session its old path → fails at "one
/// open document", the library no longer knowing the moved file for an open one.
#[test]
fn an_open_document_moved_and_renamed_saves_where_it_went() {
    let mut d = Driver::new("manage");
    d.key("Ctrl+S");
    d.key("Ctrl+O");
    d.click("All files");
    d.click("New project");
    d.type_text("Site");
    d.click("Create project");
    // The one card in the list, not the tab that has its name too.
    let menu = |d: &mut Driver, row: &str| {
        let card = d.seen().named("icon:browsers");
        assert_eq!(card.len(), 1, "one open document\n{}", d.describe());
        d.right_click_at(card[0].at);
        d.click(row);
    };
    menu(&mut d, "Move to project");
    d.click("Site");
    menu(&mut d, "Rename");
    d.key("Ctrl+A");
    d.type_text("Landing");
    d.key("Enter");
    menu(&mut d, "Duplicate");
    let there = files(&d);
    assert_eq!(there, ["site/landing-copy.mastik", "site/landing.mastik"]);

    d.click_nth("Landing", 0);
    assert_eq!(d.app.view, View::Editor);
    draw_a_rect(&mut d, (20.0, 20.0), (120.0, 100.0));
    d.key("Ctrl+S");
    assert_eq!(files(&d), there, "one file and its copy");
    let [copy, own] = [0, 1].map(|n| d.root.join(&there[n]));
    let work = [&copy, &own].map(|p| held(p, "Rectangle 2"));
    assert_eq!(work, [0, 1], "the work is in its own");
    let [copy, own] = [copy, own].map(|p| read(&p).meta().project.clone());
    assert!(own.is_some() && own == copy, "both in the project");
}
