//! The list keyboard: the keys an open menu or dropdown list answers while it
//! holds the keyboard (`docs/context-menus.md` §8), shared by the context menus,
//! the tab menu, the library's menus and the command and script editors' menus.

use eframe::egui;

/// One keypress an open menu answers while it holds the keyboard
/// (`docs/context-menus.md` §8, R3).
///
/// A value rather than a call: the keys must be consumed before any panel runs,
/// but the row a `↓` lands on is not known until `build` has run at the bottom of
/// the frame. No type-ahead in v1 (§8).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Nav {
    Move(Step),
    /// `Enter` — run the highlighted row, or open it when it is a submenu. A no-op
    /// with nothing highlighted, so a stray `Enter` on an accidental menu commits
    /// nothing.
    Activate,
    /// `→` — open the highlighted submenu.
    Open,
    /// `←` — close the open submenu, back to its row.
    Back,
}

/// Where a highlight goes (`docs/context-menus.md` §8).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    /// `↓` — the next reachable row, wrapping. From nothing, the first.
    Next,
    /// `↑` — the previous reachable row, wrapping. From nothing, the last.
    Prev,
    First,
    Last,
}

/// [`crate::menu::navigate`] over `count` live rows by position, for the menus
/// drawn outside the registry (the tab menu, the library's). `None` when there is
/// no live row.
pub fn navigate_index(count: usize, at: Option<usize>, step: Step) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (step, at) {
        (Step::First, _) => 0,
        (Step::Last, _) => last,
        // A highlight the rebuild left behind restarts at the end the key was heading for.
        (Step::Next, None) => 0,
        (Step::Prev, None) => last,
        (Step::Next, Some(i)) => {
            if i == last {
                0
            } else {
                i + 1
            }
        }
        (Step::Prev, Some(i)) => {
            if i == 0 {
                last
            } else {
                i - 1
            }
        }
    })
}

/// Whether a pointer moved this frame, which hands a keyboard highlight back to
/// the pointer (`docs/context-menus.md` §8).
pub(crate) fn pointer_moved(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        i.events
            .iter()
            .any(|e| matches!(e, egui::Event::PointerMoved(_)))
    })
}

/// Take the next menu keypress, if there is one (`docs/context-menus.md` §8).
///
/// Called from R3's gate at the top of the frame, and it consumes **every** menu
/// key in `Events`: they must leave before any panel is drawn, so egui's widgets
/// cannot read an `↑` the menu is using. One press is answered per frame; the
/// rest of a burst (`↓` `Enter` in one slow frame) wait, in order, for the next
/// frames' calls, and are dropped once a frame passes without one. Shift and Alt
/// do not stop a key counting; Ctrl and Cmd do.
pub(crate) fn read_nav(ctx: &egui::Context) -> Option<Nav> {
    let pass = ctx.cumulative_pass_nr();
    let id = egui::Id::unique("list-nav-queue");
    let fresh: Vec<Nav> = ctx.input_mut(|i| {
        let mut out = Vec::new();
        i.events.retain(|e| match e {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } if modifiers.matches_logically(egui::Modifiers::NONE) => match nav_of(*key) {
                Some(nav) => {
                    out.push(nav);
                    false
                }
                None => true,
            },
            _ => true,
        });
        out
    });
    let (next, waiting) = ctx.data_mut(|d| {
        let (last, mut queue) = d
            .get_temp::<(u64, std::collections::VecDeque<Nav>)>(id)
            .unwrap_or_default();
        // A wait across a frame with no menu open would land on another menu.
        if last + 1 < pass {
            queue.clear();
        }
        queue.extend(fresh);
        let next = queue.pop_front();
        let waiting = !queue.is_empty();
        d.insert_temp(id, (pass, queue));
        (next, waiting)
    });
    if waiting {
        ctx.request_repaint();
    }
    next
}

/// What `key` does in an open menu.
fn nav_of(key: egui::Key) -> Option<Nav> {
    Some(match key {
        egui::Key::ArrowDown => Nav::Move(Step::Next),
        egui::Key::ArrowUp => Nav::Move(Step::Prev),
        egui::Key::Home => Nav::Move(Step::First),
        egui::Key::End => Nav::Move(Step::Last),
        egui::Key::Enter => Nav::Activate,
        egui::Key::ArrowRight => Nav::Open,
        egui::Key::ArrowLeft => Nav::Back,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// One frame's `↓` `↓` `Enter` is answered over three frames, in order, and
    /// none of the keys is left in `Events` for a panel to read.
    /// flip: `read_nav` answering only the first key and dropping the rest →
    /// fails at "the second step".
    #[test]
    fn a_burst_of_menu_keys_is_answered_in_order() {
        let ctx = crate::theme::test_context();
        let mut got = Vec::new();
        let mut left = Vec::new();
        for events in [
            vec![
                key(egui::Key::ArrowDown),
                key(egui::Key::ArrowDown),
                key(egui::Key::Enter),
            ],
            vec![],
            vec![],
            vec![],
        ] {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                got.push(read_nav(ui.ctx()));
                left.push(ui.input(|i| i.events.len()));
            });
        }
        let down = Some(Nav::Move(Step::Next));
        assert_eq!(got[0], down, "the first step");
        assert_eq!(got[1], down, "the second step");
        assert_eq!(got[2], Some(Nav::Activate), "then Enter");
        assert_eq!(got[3], None, "nothing more");
        assert_eq!(left[0], 0, "no menu key left for a panel");
    }

    /// Keys waiting when a frame passes without a menu reading are dropped, so
    /// they never land on a menu opened later.
    #[test]
    fn waiting_keys_go_when_no_menu_reads() {
        let ctx = crate::theme::test_context();
        let burst = egui::RawInput {
            events: vec![key(egui::Key::ArrowDown), key(egui::Key::Enter)],
            ..Default::default()
        };
        let _ = ctx.run_ui(burst, |ui| assert!(read_nav(ui.ctx()).is_some()));
        let _ = ctx.run_ui(Default::default(), |_| {});
        let _ = ctx.run_ui(Default::default(), |ui| {
            assert_eq!(read_nav(ui.ctx()), None, "the Enter is dropped");
        });
    }
}
