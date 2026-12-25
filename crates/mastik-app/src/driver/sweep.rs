//! Every control on a few common screens clicked in turn, then right-clicked:
//! nothing panics, the document stays sound, and Escape puts away whatever came up.

use super::controls::Control;
use super::{Driver, on_a_deep_stack};
use crate::app::{TopMenu, View};
use eframe::egui::{Pos2, pos2, vec2};
use mastik_core::kurbo::Point;
use std::collections::HashSet;

/// How many Escapes a person may need: a popup over a dialog's field, the field,
/// then the dialog.
const ESCAPES: usize = 3;

/// On the window's title bar, where the pointer lights nothing: a row under it
/// shows controls of its own.
const AWAY: Pos2 = pos2(800.0, 18.0);

/// What is up over the editor or the library, if anything is.
pub(super) fn up(d: &Driver) -> Option<&'static str> {
    let app = &d.app;
    let library = app.view == View::Dashboard;
    let all = [
        ("a dialog", app.modal_is_up()),
        ("a library dialog", library && !app.library_keys_are_free()),
        ("a library menu", library && app.library_menu_open()),
        ("the palette", app.palette.is_some()),
        ("a context menu", app.context_menu.is_some()),
        ("a top bar menu", app.open_menu != TopMenu::None),
        ("an inspector popover", app.popovers.any()),
        ("a tool flyout", app.rail.flyout.is_some()),
        ("a popup", eframe::egui::Popup::is_any_open(&d.ctx)),
    ];
    all.into_iter().find(|(_, up)| *up).map(|(what, _)| what)
}

fn select(d: &mut Driver, name: &str) {
    let ids = d.layers_named(name);
    assert_eq!(ids.len(), 1, "fixture: one {name:?}");
    d.app.session.selection.set(ids);
    d.settle();
}

/// The app after `steps`, tall enough to show every card of the inspector.
fn screen(steps: &dyn Fn(&mut Driver)) -> Driver {
    let mut d = Driver::new("sweep");
    d.screen = vec2(1440.0, 1500.0);
    d.settle();
    steps(&mut d);
    d.move_to(AWAY);
    d.settle();
    d
}

/// What a control shows and where.
type Spot = (String, [i32; 4]);

fn spot(c: &Control) -> Spot {
    let r = c.rect;
    let place = [r.min.x, r.min.y, r.width(), r.height()];
    (c.name(), place.map(|v| v.round() as i32))
}

fn nothing_selected(d: &mut Driver) {
    d.key("Escape");
}

/// Press each control of the screen `steps` lead to. At least `least` of the
/// presses must open something, or the sweep sees nothing.
fn sweep(least: usize, steps: fn(&mut Driver)) {
    on_a_deep_stack(|| opens(least, &press_each(None, &HashSet::new(), &steps)));
}

/// `sweep` without what the screen with nothing selected shows in the same place,
/// so the bars and panes round a card are not pressed again for each card.
fn sweep_new(least: usize, steps: fn(&mut Driver)) {
    on_a_deep_stack(|| {
        let plain = screen(&nothing_selected).seen().controls;
        let known = plain.iter().map(spot).collect();
        opens(least, &press_each(None, &known, &steps));
    });
}

fn opens(least: usize, opened: &[String]) {
    let all = opened.join("\n");
    assert!(opened.len() >= least, "only {} open:\n{all}", opened.len());
}

/// Click, then right-click, each control but those `known` of the screen `steps`
/// lead to, which has `over` up already. Answers the presses that opened
/// something; what is wrong is said by control.
fn press_each(
    over: Option<&str>,
    known: &HashSet<Spot>,
    steps: &dyn Fn(&mut Driver),
) -> Vec<String> {
    // How the app stands: its history, its tool, and where every control is.
    let stands = |d: &Driver| {
        let session = &d.app.session;
        let controls = d.seen().controls;
        let places: Vec<_> = controls.iter().map(|c| (c.rect, c.enabled)).collect();
        let history = (session.history.current(), session.history.undone().count());
        (history, d.app.tool, d.app.front_tab(), places)
    };
    let first = screen(steps);
    assert_eq!(up(&first), over, "fixture: what is up");
    let controls = first.seen().controls;
    let stood = stands(&first);
    let mut ready = Some(first);
    let mut faults = Vec::new();
    let mut opened = Vec::new();
    let new = controls.iter().filter(|c| !known.contains(&spot(c)));
    for c in new.filter(|c| c.enabled) {
        for right in [false, true] {
            // An app the last press left as it was serves again.
            let mut d = ready.take().unwrap_or_else(|| screen(steps));
            // Each app mints its own ids.
            let selected = d.app.session.selection.ids().to_vec();
            let press = std::panic::AssertUnwindSafe(|| {
                match right {
                    true => d.right_click_at(c.at),
                    false => d.click_at(c.at),
                }
                let came = up(&d).filter(|what| Some(*what) != over);
                for _ in 0..ESCAPES {
                    if up(&d).is_none() {
                        break;
                    }
                    d.key("Escape");
                }
                // The ✕ closed the window, and what was up went with it.
                let left = up(&d).filter(|_| !d.closed);
                let sound = d.check_document();
                (d, came, left, sound)
            });
            let verb = if right { "right-click" } else { "click" };
            let said = format!("{verb} {:?} at {:?}", c.name(), c.at);
            let Ok((d, came, left, sound)) = std::panic::catch_unwind(press) else {
                faults.push(format!("{said}: panicked"));
                continue;
            };
            opened.extend(came.map(|what| format!("{said}: {what}")));
            faults.extend(left.map(|what| format!("{said}: {what} stays up through Escape")));
            faults.extend(sound.err().map(|why| format!("{said}: {why}")));
            // Escape lets the selection go too.
            let mut d = d;
            d.app.session.selection.set(selected);
            d.move_to(AWAY);
            d.settle();
            if !d.closed && left.is_none() && stands(&d) == stood {
                ready = Some(d);
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    opened
}

/// flip: `settings_ui` never reading `should_close` → fails at the top bar's
/// *Settings*, "a dialog stays up".
#[test]
fn every_control_with_nothing_selected() {
    sweep(15, nothing_selected);
}

#[test]
fn every_control_of_a_rectangle() {
    sweep(15, |d| {
        d.key("R");
        d.drag_world(Point::new(40.0, 40.0), Point::new(140.0, 120.0));
        d.key("Ctrl+S");
    });
}

#[test]
fn every_control_of_a_text() {
    sweep_new(5, |d| select(d, "Text 1"));
}

#[test]
fn every_control_of_a_frame() {
    sweep_new(5, |d| select(d, "Frame 1"));
}

#[test]
fn every_control_of_several_layers() {
    sweep_new(5, |d| {
        let names = ["Text 1", "Ellipse 1", "Rectangle 1"];
        let ids = names.iter().flat_map(|n| d.layers_named(n)).collect();
        d.app.session.selection.set(ids);
        d.settle();
    });
}

#[test]
#[ignore = "slow, and a step of its own on CI: cargo test -p mastik-app --bin mastik -- driver::sweep --ignored"]
fn every_control_of_an_auto_layout_frame() {
    sweep_new(5, |d| {
        select(d, "Frame 1");
        d.click("Flex");
    });
}

#[test]
#[ignore = "slow, and a step of its own on CI: cargo test -p mastik-app --bin mastik -- driver::sweep --ignored"]
fn every_control_of_an_instance() {
    sweep_new(5, super::draw_an_instance);
}

#[test]
#[ignore = "slow, and a step of its own on CI: cargo test -p mastik-app --bin mastik -- driver::sweep --ignored"]
fn every_control_of_a_chart() {
    sweep_new(5, super::draw_a_chart);
}

#[test]
#[ignore = "slow, and a step of its own on CI: cargo test -p mastik-app --bin mastik -- driver::sweep --ignored"]
fn every_control_of_a_picture() {
    sweep_new(5, |d| {
        let file = d.root.join("picture.png");
        let picture = image::RgbaImage::from_pixel(40, 30, image::Rgba([200, 80, 40, 255]));
        picture.save(&file).expect("the picture writes");
        crate::platform::file_dialog::answer(vec![file]);
        d.key("Ctrl+Shift+K");
        // Read, it waits on the pointer for where it goes.
        d.wait_for("the picture", |d| !d.app.pending_images.is_empty());
        let at = d.on_canvas(Point::new(600.0, 100.0));
        d.click_at(at);
        assert!(d.app.session.selection.single().is_some(), "it is placed");
    });
}

#[test]
fn every_control_while_editing_points() {
    sweep_new(5, |d| {
        super::draw_a_path(d);
        d.key("Enter");
    });
}

#[test]
fn every_control_in_prototype_mode() {
    sweep_new(1, |d| {
        select(d, "Rectangle 1");
        d.click_nth("icon:prototype", 0);
    });
}

/// flip: `dashboard_keys` leaving `sort_open` on Escape → fails at the sort
/// button, "a library menu stays up".
#[test]
fn every_control_of_the_library() {
    sweep(5, |d| {
        d.key("Ctrl+S");
        d.key("Ctrl+O");
        d.click("All files");
    });
}

/// The library folder's button asks for that folder, which under test opens no
/// window on the machine.
#[test]
fn the_library_folder_button_opens_the_folder() {
    let mut d = Driver::new("reveal");
    crate::panels::REVEALED.take();
    d.key("Ctrl+,");
    d.click("Library");
    d.click("icon:folder-open");
    let root = d.root.to_path_buf();
    assert_eq!(crate::panels::REVEALED.take(), Some(root));
}

/// Each tab's own controls, the card's title, tabs and buttons with the first.
#[test]
#[ignore = "slow, and a step of its own on CI: cargo test -p mastik-app --bin mastik -- driver::sweep --ignored"]
fn every_control_of_the_settings() {
    on_a_deep_stack(|| {
        let mut known = HashSet::new();
        for tab in [
            "General",
            "Library",
            "Canvas",
            "Text",
            "Assets",
            "Assistant",
        ] {
            let steps = |d: &mut Driver| {
                d.key("Ctrl+,");
                d.click(tab);
            };
            let shown: Vec<Spot> = screen(&steps).seen().controls.iter().map(spot).collect();
            let new = shown.iter().any(|s| !known.contains(s));
            assert!(new, "fixture: {tab} shows rows of its own");
            press_each(Some("a dialog"), &known, &steps);
            known.extend(shown);
        }
    });
}
