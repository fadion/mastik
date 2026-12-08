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

/// Take this frame's menu keypress, if there is one (`docs/context-menus.md` §8).
///
/// Called from R3's gate at the top of the frame, and it consumes: the keys must
/// leave `Events` before any panel is drawn, so egui's widgets cannot read an `↑`
/// the menu is using. Bare keys only (`Modifiers::NONE`); one press per frame.
pub(crate) fn read_nav(ctx: &egui::Context) -> Option<Nav> {
    let none = egui::Modifiers::NONE;
    ctx.input_mut(|i| {
        [
            (egui::Key::ArrowDown, Nav::Move(Step::Next)),
            (egui::Key::ArrowUp, Nav::Move(Step::Prev)),
            (egui::Key::Home, Nav::Move(Step::First)),
            (egui::Key::End, Nav::Move(Step::Last)),
            (egui::Key::Enter, Nav::Activate),
            (egui::Key::ArrowRight, Nav::Open),
            (egui::Key::ArrowLeft, Nav::Back),
        ]
        .into_iter()
        .find(|(key, _)| i.consume_key(none, *key))
        .map(|(_, nav)| nav)
    })
}
