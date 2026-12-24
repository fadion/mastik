//! Every control on a few common screens clicked in turn, then right-clicked:
//! nothing panics, the document stays sound, and Escape puts away whatever came up.

use super::Driver;
use crate::app::TopMenu;
use eframe::egui::{Pos2, pos2, vec2};
use mastik_core::kurbo::Point;

/// How many Escapes a person may need: a popup over a dialog's field, the field,
/// then the dialog.
const ESCAPES: usize = 3;

/// On the window's title bar, where the pointer lights nothing: a row under it
/// shows controls of its own.
const AWAY: Pos2 = pos2(800.0, 18.0);

/// What is up over the editor, if anything is.
fn up(d: &Driver) -> Option<&'static str> {
    let app = &d.app;
    let all = [
        ("a dialog", app.modal_is_up()),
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
fn screen(steps: fn(&mut Driver)) -> Driver {
    let mut d = Driver::new("sweep");
    d.screen = vec2(1440.0, 1500.0);
    d.settle();
    steps(&mut d);
    d.move_to(AWAY);
    d.settle();
    assert_eq!(up(&d), None, "fixture: nothing is up");
    d
}

/// Click, then right-click, each control of the screen `steps` lead to. At least
/// `least` of the two hundred odd presses must open something, or the sweep sees
/// nothing. Only what is wrong is said, by control.
fn sweep(least: usize, steps: fn(&mut Driver)) {
    // How the app stands: its history, its tool, and where every control is.
    let stands = |d: &Driver| {
        let session = &d.app.session;
        let controls = d.seen().controls;
        let places: Vec<_> = controls.iter().map(|c| (c.rect, c.enabled)).collect();
        let history = (session.history.current(), session.history.undone().count());
        (history, d.app.tool, d.app.front_tab(), places)
    };
    let first = screen(steps);
    let controls = first.seen().controls;
    let stood = stands(&first);
    let mut ready = Some(first);
    let mut faults = Vec::new();
    let mut opened = Vec::new();
    for c in controls.iter().filter(|c| c.enabled) {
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
                let came = up(&d);
                for _ in 0..ESCAPES {
                    if up(&d).is_none() {
                        break;
                    }
                    d.key("Escape");
                }
                let left = up(&d);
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
    let opened = (opened.len(), opened.join("\n"));
    assert!(opened.0 >= least, "only {} open:\n{}", opened.0, opened.1);
}

/// flip: `settings_ui` never reading `should_close` → fails at the top bar's
/// *Settings*, "a dialog stays up".
#[test]
fn every_control_with_nothing_selected() {
    sweep(15, |d| d.key("Escape"));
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
    sweep(15, |d| select(d, "Text 1"));
}

#[test]
fn every_control_of_a_frame() {
    sweep(15, |d| select(d, "Frame 1"));
}

#[test]
fn every_control_of_several_layers() {
    sweep(15, |d| {
        let names = ["Text 1", "Ellipse 1", "Rectangle 1"];
        let ids = names.iter().flat_map(|n| d.layers_named(n)).collect();
        d.app.session.selection.set(ids);
        d.settle();
    });
}
