//! Keyboard focus, the focus ring, the Escape/Tab/arrow-key bookkeeping the panels share, and
//! the app's own double-click count.

use super::*;

/// How far a [`focus_ring`] sits outside the widget it marks; the ring's corner is
/// [`BUTTON_R`] plus this gap, to stay concentric with the button.
const FOCUS_GAP: f32 = 2.0;

/// Where widget `id` was registered, this pass or the last, read without side
/// effects. Not `Context::read_response`: building a `Response` surrenders the
/// widget's focus on a frame whose click landed elsewhere, so reading the focused
/// widget that way drops a field focused by the click that opened it.
pub fn widget_rect(ctx: &egui::Context, id: egui::Id) -> Option<egui::WidgetRect> {
    ctx.viewport(|v| {
        v.this_pass
            .widgets
            .get(id)
            .or_else(|| v.prev_pass.widgets.get(id))
            .copied()
    })
}

/// Keyboard focus for one frame, like CSS `:focus-visible`. Made at the top of the
/// frame body, before any widget runs; dropped after the last, on every return
/// path. On drop it moves a `Tab` an open surface held ([`hold_tab`]) and paints
/// [`focus_ring`]. Every focusable control gets both without doing anything.
pub struct KeyboardFocus {
    ctx: egui::Context,
    /// This frame's `Tab`, `Some(true)` with `Shift`, unless the canvas keeps it.
    tab: Option<bool>,
    /// Whether `begin` moved it along an open surface.
    held: bool,
    /// Whether anything held the focus as the frame began.
    focused: bool,
}

impl KeyboardFocus {
    /// Updates the visibility latch (`Tab` turns it on, a pointer press or `Escape`
    /// off) and, when a surface held `Tab` last frame, moves this frame's `Tab`
    /// along it before any widget runs, taking it from egui. Moved here rather than
    /// after the widgets, so the control gaining the focus sees `gained_focus` and a
    /// field selects its text. `canvas_tab`: the canvas has a use for `Tab` (a text
    /// session, a path's points), which it keeps while no control holds the focus.
    pub fn begin(ctx: &egui::Context, canvas_tab: bool) -> Self {
        // Reads and writes one at a time: the context lock is not re-entrant.
        let pressed = ctx.input(|i| tab_pressed(&i.events));
        let keyed = ctx
            .data_mut(|d| d.remove_temp::<bool>(keyed_press_id()))
            .is_some();
        let pointed = !keyed && ctx.input(|i| i.pointer.any_pressed());
        let escaped = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let focused = ctx.memory(|m| m.focused());
        // Spent here, so a control keeps `Tab` only on frames it asked to.
        let kept = ctx.data_mut(|d| {
            let kept = d.get_temp::<egui::Id>(kept_tab_id());
            d.remove::<egui::Id>(kept_tab_id());
            kept
        });
        let tab = pressed
            .filter(|_| focused.is_some() || !canvas_tab)
            .filter(|_| focused.is_none() || focused != kept);
        let open = ctx.data(|d| d.get_temp::<Option<egui::LayerId>>(open_id()).flatten());
        let held = match (tab, open) {
            (Some(_), Some(top)) => holds(ctx, top, focused),
            _ => false,
        };
        ctx.data_mut(|d| {
            let was = d.get_temp::<bool>(visible_id()).unwrap_or(false);
            d.insert_temp(visible_id(), (was || tab.is_some()) && !pointed && !escaped);
            d.remove::<Vec<egui::LayerId>>(holders_id());
        });
        if let (true, Some(top), Some(back)) = (held, open, tab) {
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            cycle_focus(ctx, top, back, Pass::Last);
        }
        Self {
            ctx: ctx.clone(),
            tab,
            held,
            focused: focused.is_some(),
        }
    }
}

/// Whether the open surface on `top` takes a `Tab`: while nothing is focused, the
/// focus is on it, or it is a modal. A card the person tabs past (Find, Colour
/// review) leaves a focus in the panels to walk them.
fn holds(ctx: &egui::Context, top: egui::LayerId, focused: Option<egui::Id>) -> bool {
    let modal = ctx.memory(|m| m.top_modal_layer()).is_some();
    let on = focused
        .and_then(|id| widget_rect(ctx, id))
        .map(|w| w.layer_id);
    modal || focused.is_none() || on == Some(top)
}

impl Drop for KeyboardFocus {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let ctx = &self.ctx;
        let holders = ctx
            .data(|d| d.get_temp::<Vec<egui::LayerId>>(holders_id()))
            .unwrap_or_default();
        // The higher `Order` wins; within one, the area on top of it, else the later.
        let top = holders
            .into_iter()
            .reduce(|a, b| match a.order.cmp(&b.order) {
                std::cmp::Ordering::Greater => a,
                std::cmp::Ordering::Less => b,
                std::cmp::Ordering::Equal => {
                    match ctx.memory(|m| m.areas().top_layer_id(a.order)) == Some(a) {
                        true => a,
                        false => b,
                    }
                }
            });
        let was_open = ctx.data(|d| d.get_temp::<Option<egui::LayerId>>(open_id()).flatten());
        ctx.data_mut(|d| d.insert_temp(open_id(), top));
        // A surface that opened this frame was not there for `begin` to move the
        // key along: egui kept it, and a move it made into the surface stands. Only
        // from no focus, as `holds` asks.
        if let (Some(top), Some(back), false, None, false) =
            (top, self.tab, self.held, was_open, self.focused)
        {
            cycle_focus(ctx, top, back, Pass::ThisUnlessIn);
        }
        focus_ring(ctx);
    }
}

fn visible_id() -> egui::Id {
    egui::Id::unique("focus-visible")
}

/// The layers that called [`hold_tab`] this frame.
fn holders_id() -> egui::Id {
    egui::Id::unique("focus-holders")
}

/// The topmost surface that held `Tab` at the end of last frame, if any.
fn open_id() -> egui::Id {
    egui::Id::unique("focus-surface-open")
}

/// Keeps `Tab` inside the surface this `ui` draws: a popover, a dialog, a card
/// over the canvas. Call it anywhere in the surface's body, every frame it shows.
/// The first `Tab` after it opens focuses its first control and `Shift+Tab` its
/// last; from either end the focus wraps round, never leaving for the panels
/// behind it. When several are open, the topmost holds.
pub fn hold_tab(ui: &egui::Ui) {
    let layer = ui.layer_id();
    ui.ctx().data_mut(|d| {
        let holders = d.get_temp_mut_or_default::<Vec<egui::LayerId>>(holders_id());
        if !holders.contains(&layer) {
            holders.push(layer);
        }
    });
}

/// Leaves `Tab` with the focused control `id`, which reads it itself (the chart
/// data grid moves its cursor), rather than [`hold_tab`]'s surface moving the
/// focus on. It holds for the next frame only, so call it on every frame `id`
/// wants the key; egui's own focus lock filter does not reach the surface's ring.
pub fn keep_tab(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| d.insert_temp(kept_tab_id(), id));
}

/// The control that called [`keep_tab`] last frame.
fn kept_tab_id() -> egui::Id {
    egui::Id::unique("focus-kept-tab")
}

/// Spends this frame's `Escape` on the popup open last frame: one press closes the
/// open dropdown, menu or suggestion list and nothing else, so neither the surface
/// hosting it nor the canvas's selection hears it. Called once at the top of the
/// frame body, before any key reader. egui's own popups (a `ComboBox`,
/// `Popup::menu`, a context menu) are closed here; one the app holds open asks for
/// the press with [`keep_escape`] and closes on [`popup_escaped`]. A modal, or a
/// surface holding the keyboard as one, asks with [`keep_modal_escape`] and is
/// given the press next, while no popup is open ([`modal_escaped`]). A popover (a
/// card hosting popups of its own) asks with [`keep_popover_escape`] and is given
/// the press only while neither is up.
pub fn claim_popup_escape(ctx: &egui::Context) {
    // One accessor at a time: the context lock is not re-entrant.
    let kept = ctx
        .data_mut(|d| d.remove_temp::<bool>(kept_escape_id()))
        .is_some();
    let modal = ctx
        .data_mut(|d| d.remove_temp::<bool>(kept_modal_escape_id()))
        .is_some();
    let popover = ctx
        .data_mut(|d| d.remove_temp::<bool>(kept_popover_escape_id()))
        .is_some();
    let open = kept || egui::Popup::is_any_open(ctx);
    let pressed = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let claimed = open && pressed;
    let modal_claimed = !open && modal && pressed;
    let popover_claimed = !open && !modal && popover && pressed;
    if claimed {
        spend_escape(ctx);
        egui::Popup::close_all(ctx);
    }
    ctx.data_mut(|d| {
        d.insert_temp(escaped_id(), claimed);
        d.insert_temp(modal_escaped_id(), modal_claimed);
        d.insert_temp(popover_escaped_id(), popover_claimed);
    });
}

/// Removes this frame's `Escape` presses from the input, so no reader after this
/// one hears them: neither the app's readers nor egui's own popups, modals and
/// focus, which all count the key events.
pub fn spend_escape(ctx: &egui::Context) {
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            !matches!(
                e,
                egui::Event::Key {
                    key: egui::Key::Escape,
                    ..
                }
            )
        });
    });
}

/// Marks a modal, or a surface holding the keyboard over the editor as one does
/// (the command bar, the player while it holds the keys), as up, so next frame's
/// `Escape` is its when no popup is open, and never a popover's under it. Call it
/// on every frame the surface ends still up, never on the one it closes on, or
/// the next press is lost to it. The press stays in the input for it to read.
/// `MastikApp::frame_body` calls it for every modal `dialog_is_up` names and
/// the palette; the publish popover takes `Escape` as a popover does.
pub fn keep_modal_escape(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(kept_modal_escape_id(), true));
}

/// Whether [`claim_popup_escape`] gave this frame's `Escape` to a modal: one was
/// up last frame and no popup was open.
pub fn modal_escaped(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(modal_escaped_id()))
        .unwrap_or(false)
}

/// Marks a popup whose open state the app holds (not egui's memory) as open, so
/// next frame's `Escape` is [`claim_popup_escape`]'s. Call it on every frame the
/// popup ends still open, never on one it closes on (a pick, a press away), or
/// the next press is spent on a popup no longer there. Close it when
/// [`popup_escaped`] says so.
pub fn keep_escape(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(kept_escape_id(), true));
}

/// Whether [`claim_popup_escape`] spent this frame's `Escape` on an open popup.
pub fn popup_escaped(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(escaped_id()))
        .unwrap_or(false)
}

/// Marks a popover the app holds open (an inspector popover, a top-bar dropdown,
/// the contrast fix card) as open, so next frame's `Escape` is its when no popup
/// inside or over it was open and no modal stood over it (so a popover is never
/// hosted inside a modal). Call it every frame the popover shows, and close it
/// on [`popover_escaped`] after drawing its body. The press stays in the input: a
/// typed field in the popover reads it to give its text up, where its loss of
/// focus alone would commit it. `MastikApp::route_keys` reads
/// [`popover_escaped`] so no rung of the ladder pays out.
pub fn keep_popover_escape(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(kept_popover_escape_id(), true));
}

/// Whether [`claim_popup_escape`] gave this frame's `Escape` to an open popover.
pub fn popover_escaped(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(popover_escaped_id()))
        .unwrap_or(false)
}

/// Set by [`keep_escape`], spent by the next [`claim_popup_escape`].
fn kept_escape_id() -> egui::Id {
    egui::Id::unique("popup-kept-escape")
}

/// Set by [`keep_popover_escape`], spent by the next [`claim_popup_escape`].
fn kept_popover_escape_id() -> egui::Id {
    egui::Id::unique("popover-kept-escape")
}

/// Set by [`keep_modal_escape`], spent by the next [`claim_popup_escape`].
fn kept_modal_escape_id() -> egui::Id {
    egui::Id::unique("modal-kept-escape")
}

/// This frame's answer of [`claim_popup_escape`] for a modal.
fn modal_escaped_id() -> egui::Id {
    egui::Id::unique("modal-escaped")
}

/// This frame's answer of [`claim_popup_escape`] for a popup.
fn escaped_id() -> egui::Id {
    egui::Id::unique("popup-escaped")
}

/// This frame's answer of [`claim_popup_escape`] for a popover.
fn popover_escaped_id() -> egui::Id {
    egui::Id::unique("popover-escaped")
}

/// Moves the focus one stop along the surface `ui` draws, as `Tab` (or, `back`,
/// `Shift+Tab`) would: for a control that kept this frame's `Tab` ([`keep_tab`])
/// and finds it has no use for it after all.
pub fn pass_tab(ui: &egui::Ui, back: bool) {
    cycle_focus(ui.ctx(), ui.layer_id(), back, Pass::Last);
}

/// Which frame's controls [`cycle_focus`] walks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// Last frame's, before this one's widgets run.
    Last,
    /// This frame's, after its widgets; a focus already on the layer stands.
    ThisUnlessIn,
}

/// Moves the focus one tab stop along `layer`'s controls, in the order they were
/// laid out, wrapping at either end. A focus outside the layer enters at the end
/// the key points to.
fn cycle_focus(ctx: &egui::Context, layer: egui::LayerId, back: bool, pass: Pass) {
    let mut stops: Vec<egui::Id> = Vec::new();
    ctx.viewport(|v| {
        let widgets = match pass {
            Pass::Last => &v.prev_pass.widgets,
            Pass::ThisUnlessIn => &v.this_pass.widgets,
        };
        for w in widgets.get_layer(layer) {
            if w.enabled && w.sense.is_focusable() && !stops.contains(&w.id) {
                stops.push(w.id);
            }
        }
    });
    if stops.is_empty() {
        return;
    }
    let focused = ctx.memory(|m| m.focused());
    let at = focused.and_then(|f| stops.iter().position(|&s| s == f));
    if pass == Pass::ThisUnlessIn && at.is_some() {
        return;
    }
    let n = stops.len();
    let next = match (at, back) {
        (Some(i), false) => (i + 1) % n,
        (Some(i), true) => (i + n - 1) % n,
        (None, false) => 0,
        (None, true) => n - 1,
    };
    ctx.memory_mut(|m| m.request_focus(stops[next]));
    // The ring comes a frame after the focus, and nothing else asks for that frame.
    ctx.request_repaint();
}

/// Whether the keyboard moved the focus last: on after `Tab`, off at any pointer
/// press. The pointer never shows [`focus_ring`].
pub fn focus_visible(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(visible_id()))
        .unwrap_or(false)
}

/// The accent hairline outside whatever the keyboard has focused, painted last on
/// the focused widget's own layer so it sits under any surface above it, and cut
/// where the widget is. Never on a text entry, whose [`typing_edge`] already says
/// where keys go, and not on the frame focus arrives: a number field becomes its
/// text entry only on its next frame.
pub(super) fn focus_ring(ctx: &egui::Context) {
    if !focus_visible(ctx) {
        return;
    }
    let Some(id) = ctx.memory(|m| m.focused()) else {
        return;
    };
    if !ctx.memory(|m| m.had_focus_last_frame(id)) {
        ctx.request_repaint();
        return;
    }
    if egui::TextEdit::load_state(ctx, id).is_some() {
        return;
    }
    let Some(w) = ctx.viewport(|v| v.this_pass.widgets.get(id).copied()) else {
        return;
    };
    let ring = w.rect.expand(FOCUS_GAP);
    if !w.interact_rect.is_positive() {
        // Scrolled wholly out of view.
        return;
    }
    let clip = ring_clip(w.rect, w.interact_rect, ring.expand(1.0));
    ctx.layer_painter(w.layer_id)
        .with_clip_rect(clip)
        .rect_stroke(
            ring,
            egui::CornerRadius::same(BUTTON_R + FOCUS_GAP as u8),
            egui::Stroke::new(1.0, color::accent()),
            egui::StrokeKind::Outside,
        );
}

/// Where a focus ring may paint: all of `room` (the ring and its stroke), except on
/// a side where `shown`, the widget `rect` cut to its clip, was cut; there, at the
/// cut. Cutting to `shown` itself would hide a ring that lies outside it.
fn ring_clip(rect: egui::Rect, shown: egui::Rect, room: egui::Rect) -> egui::Rect {
    let side = |cut: bool, at: f32, open: f32| if cut { at } else { open };
    egui::Rect::from_min_max(
        egui::pos2(
            side(shown.min.x > rect.min.x, shown.min.x, room.min.x),
            side(shown.min.y > rect.min.y, shown.min.y, room.min.y),
        ),
        egui::pos2(
            side(shown.max.x < rect.max.x, shown.max.x, room.max.x),
            side(shown.max.y < rect.max.y, shown.max.y, room.max.y),
        ),
    )
}

/// Scrolls the scroll area whose content `ui` is so the control the keyboard just
/// focused is in view. Call it last inside the content of a scroll area that holds
/// tab stops; a focus outside the content, or one the pointer gave, is left alone.
pub fn keep_focus_in_view(ui: &egui::Ui) {
    let ctx = ui.ctx();
    if !focus_visible(ctx) {
        return;
    }
    let Some(id) = ctx.memory(|m| m.focused()) else {
        return;
    };
    let Some(w) = ctx.viewport(|v| v.this_pass.widgets.get(id).copied()) else {
        return;
    };
    // Once per focus: a person scrolling the focused control away is not undone.
    let key = ui.scope_id().with("focus-scrolled");
    if ctx.data(|d| d.get_temp::<egui::Id>(key)) == Some(id) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(key, id));
    let ring = w.rect.expand(FOCUS_GAP + 1.0);
    if w.layer_id == ui.layer_id()
        && ui.min_rect().intersects(w.rect)
        && !ui.clip_rect().contains_rect(ring)
    {
        ui.scroll_to_rect(ring, None);
    }
}

/// The arrow keys a focused control reads for itself this frame: `-1`, `0` or `1`
/// on each axis (`y` down the screen), and whether `Shift` asks the coarse step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Arrows {
    pub x: i8,
    pub y: i8,
    pub coarse: bool,
}

impl Arrows {
    /// Whether any arrow this control reads was pressed.
    pub fn any(self) -> bool {
        self.x != 0 || self.y != 0
    }
}

/// The arrows on the axes `x` and `y` name, for a control that moves a value with
/// them (a slider, a plane, a tree row's fold) while `resp` holds the focus. They
/// are taken from egui, which otherwise moves the focus to the neighbour that way;
/// the other axis still does. Bare or with `Shift`; any other modifier is not
/// read. Nothing without the focus.
pub fn arrow_keys(ui: &egui::Ui, resp: &egui::Response, x: bool, y: bool) -> Arrows {
    if !resp.has_focus() {
        return Arrows::default();
    }
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            resp.id,
            egui::EventFilter {
                horizontal_arrows: x,
                vertical_arrows: y,
                ..Default::default()
            },
        );
    });
    let keys = ui.input(|i| {
        let m = i.modifiers;
        if !(m.is_none() || m.shift_only()) {
            return Arrows::default();
        }
        let step = |less: egui::Key, more: egui::Key| {
            i8::from(i.key_pressed(more)) - i8::from(i.key_pressed(less))
        };
        Arrows {
            x: if x {
                step(egui::Key::ArrowLeft, egui::Key::ArrowRight)
            } else {
                0
            },
            y: if y {
                step(egui::Key::ArrowUp, egui::Key::ArrowDown)
            } else {
                0
            },
            coarse: m.shift,
        }
    });
    // An arrow read here is not also egui's: a focus that arrived this frame
    // carries no filter yet, and egui would move it on at the frame's end.
    if keys.any() {
        ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    }
    keys
}

/// Where the primary button is pressing, clicking or dragging `resp`, for a control
/// whose press is a value (a slider, a colour plane). A right-click, including the
/// one `Shift+F10` makes at the control's middle, is its menu and moves nothing.
pub fn primary_press_pos(ui: &egui::Ui, resp: &egui::Response) -> Option<egui::Pos2> {
    let primary = resp.clicked()
        || resp.dragged_by(egui::PointerButton::Primary)
        || resp.drag_stopped_by(egui::PointerButton::Primary)
        || resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    primary.then(|| resp.interact_pointer_pos()).flatten()
}

/// Whether the focused control `resp` was asked to rename what it stands for, or
/// to type into the cell it is: `F2` or `Ctrl+R`, the keys rename has everywhere.
pub fn rename_key(ui: &egui::Ui, resp: &egui::Response) -> bool {
    resp.has_focus()
        && ui.input(|i| {
            i.modifiers.is_none() && i.key_pressed(egui::Key::F2)
                || i.modifiers.command_only() && i.key_pressed(egui::Key::R)
        })
}

/// Whether the focused control `resp` was asked for the list behind it (a split
/// button's choices, a tool group's members): `Alt+↓`, as a dropdown opens.
pub fn list_key(ui: &egui::Ui, resp: &egui::Response) -> bool {
    resp.has_focus()
        && ui.input(|i| {
            i.modifiers.alt && !i.modifiers.command && i.key_pressed(egui::Key::ArrowDown)
        })
}

/// `Shift+F10` on a focused control is a right-click on it, as on every desktop:
/// rewritten in the raw input (`App::raw_input_hook`) as a secondary press and
/// release at the middle of the control's visible part, so every right-click menu
/// opens from the keys. The pointer stays there until the mouse moves; the ring
/// stays up. A control scrolled out of view, or under another surface, is left.
pub fn menu_key_as_right_click(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let Some(at) = raw.events.iter().position(|e| {
        matches!(e, egui::Event::Key {
            key: egui::Key::F10,
            pressed: true,
            modifiers,
            ..
        } if modifiers.shift_only())
    }) else {
        return;
    };
    let Some(id) = ctx.memory(|m| m.focused()) else {
        return;
    };
    // A text entry keeps its keys; it has no menu of its own here.
    if egui::TextEdit::load_state(ctx, id).is_some() {
        return;
    }
    let Some(w) = widget_rect(ctx, id) else {
        return;
    };
    let pos = w.interact_rect.center();
    // The press goes to whatever is on top there, which must be the control.
    let on_top = match ctx.layer_id_at(pos) {
        Some(top) => top == w.layer_id,
        // No area there: the panels' own ground.
        None => w.layer_id.order == egui::Order::Background,
    };
    if !w.interact_rect.is_positive() || !on_top {
        return;
    }
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    raw.events.splice(
        at..=at,
        [egui::Event::PointerMoved(pos), press(true), press(false)],
    );
    ctx.data_mut(|d| d.insert_temp(keyed_press_id(), true));
}

/// Set for the frame [`menu_key_as_right_click`] made a press, which
/// [`KeyboardFocus::begin`] does not count as the pointer's.
fn keyed_press_id() -> egui::Id {
    egui::Id::unique("focus-keyed-press")
}

/// This frame's `Tab` going down: `Some(true)` with `Shift`, `Some(false)` alone,
/// `None` without one or with another modifier.
fn tab_pressed(events: &[egui::Event]) -> Option<bool> {
    events.iter().find_map(|e| match e {
        egui::Event::Key {
            key: egui::Key::Tab,
            pressed: true,
            modifiers,
            ..
        } if !modifiers.any() => Some(false),
        egui::Event::Key {
            key: egui::Key::Tab,
            pressed: true,
            modifiers,
            ..
        } if modifiers.shift_only() => Some(true),
        _ => None,
    })
}

/// Whether `resp`'s primary click this pass is the second of a double-click:
/// within egui's `max_double_click_delay` and `max_click_dist` of the click
/// before it, and not itself after a double.
///
/// Not `Response::double_clicked`: egui measures distance from the last click
/// only, so a click on one layer then a fast double-click on another counts 3.
/// Here the chain restarts wherever the pointer moved too far, and a third click on
/// one spot is single. The record is one per context; a click no reader asks of
/// does not enter the chain.
pub fn double_clicked(ui: &egui::Ui, resp: &egui::Response) -> bool {
    #[derive(Clone, Copy)]
    struct Last {
        time: f64,
        pos: egui::Pos2,
        double: bool,
        pass: u64,
    }
    if !resp.clicked_by(egui::PointerButton::Primary) {
        return false;
    }
    let Some(pos) = resp.interact_pointer_pos() else {
        return false;
    };
    let ctx = ui.ctx();
    // One accessor at a time — two nested take the context's lock twice.
    let pass = ctx.cumulative_pass_nr();
    let now = ctx.input(|i| i.time);
    let (delay, dist) = ctx.options(|o| {
        (
            o.input_options.max_double_click_delay,
            o.input_options.max_click_dist,
        )
    });
    let id = egui::Id::unique("mastik-double-click");
    let last: Option<Last> = ctx.data(|d| d.get_temp(id));
    if let Some(l) = last
        && l.pass == pass
        && l.pos == pos
    {
        return l.double;
    }
    let double =
        last.is_some_and(|l| !l.double && now - l.time < delay && l.pos.distance(pos) < dist);
    ctx.data_mut(|d| {
        d.insert_temp(
            id,
            Last {
                time: now,
                pos,
                double,
                pass,
            },
        )
    });
    double
}

#[cfg(test)]
mod keyboard_focus_tests {
    use super::*;

    /// A panel of two buttons and, when `open`, a popover of three that holds
    /// `Tab`, drawn after the panel as the app draws its popovers.
    struct Fixture {
        ctx: egui::Context,
        panel: Vec<egui::Id>,
        popover: Vec<egui::Id>,
        /// The popover button that saw `gained_focus` on the last frame.
        gained: Option<egui::Id>,
        shapes: Vec<egui::epaint::ClippedShape>,
    }

    impl Fixture {
        fn new() -> Self {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            Self {
                ctx,
                panel: Vec::new(),
                popover: Vec::new(),
                gained: None,
                shapes: Vec::new(),
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>, open: bool, canvas_tab: bool) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let (mut panel, mut popover) = (Vec::new(), Vec::new());
            let mut gained = None;
            let out = self.ctx.run_ui(input, |ui| {
                let _focus = KeyboardFocus::begin(ui.ctx(), canvas_tab);
                for _ in 0..2 {
                    panel.push(field_button(ui, icon::X, 28.0, FieldButton::Off).id);
                }
                if open {
                    egui::Area::new(egui::Id::unique("popover"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::pos2(400.0, 100.0))
                        .show(ui.ctx(), |ui| {
                            hold_tab(ui);
                            for _ in 0..3 {
                                let resp = field_button(ui, icon::X, 28.0, FieldButton::Off);
                                if resp.gained_focus() {
                                    gained = Some(resp.id);
                                }
                                popover.push(resp.id);
                            }
                        });
                }
            });
            self.panel = panel;
            self.popover = popover;
            self.gained = gained;
            self.shapes = out.shapes;
        }

        fn idle(&mut self, open: bool) {
            for _ in 0..3 {
                self.frame(Vec::new(), open, false);
            }
        }

        fn focused(&self) -> Option<egui::Id> {
            self.ctx.memory(|m| m.focused())
        }

        fn rings(&self) -> usize {
            self.shapes
                .iter()
                .filter(|cs| {
                    matches!(&cs.shape, egui::Shape::Rect(r)
                        if r.stroke.color == color::accent()
                            && r.stroke_kind == egui::StrokeKind::Outside)
                })
                .count()
        }
    }

    fn tab(shift: bool) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: match shift {
                true => egui::Modifiers::SHIFT,
                false => egui::Modifiers::NONE,
            },
        }]
    }

    /// An open popover takes the first `Tab` to its first control, wraps from its
    /// last to its first and back, and never lets the focus reach the panel.
    /// flip: `KeyboardFocus::begin` no longer takes the `Tab` from egui → fails at
    /// "Tab walks it in order", egui and the hold each moving the focus.
    #[test]
    fn an_open_popover_holds_tab_among_its_own_controls() {
        let mut f = Fixture::new();
        f.idle(true);
        assert_eq!(f.focused(), None, "the fixture opens with nothing focused");

        f.frame(tab(false), true, false);
        f.idle(true);
        assert_eq!(
            f.focused(),
            Some(f.popover[0]),
            "the first Tab enters the popover"
        );

        for _ in 0..2 {
            f.frame(tab(false), true, false);
            f.idle(true);
        }
        assert_eq!(f.focused(), Some(f.popover[2]), "Tab walks it in order");
        f.frame(tab(false), true, false);
        f.idle(true);
        assert_eq!(
            f.focused(),
            Some(f.popover[0]),
            "the wrap: past the last, its first"
        );
        f.frame(tab(true), true, false);
        f.idle(true);
        assert_eq!(f.focused(), Some(f.popover[2]), "and Shift+Tab wraps back");
        assert_eq!(f.rings(), 1, "the keyboard's focus wears the ring");
    }

    /// A stop a held `Tab` lands on sees `gained_focus`, which a field selects its text on.
    /// flip: `begin` leaves the held move to the frame's end → fails, nothing gained it.
    #[test]
    fn a_held_tab_lands_with_gained_focus() {
        let mut f = Fixture::new();
        f.idle(true);
        f.frame(tab(false), true, false);
        f.idle(true);
        f.frame(tab(false), true, false);
        assert_eq!(
            f.focused(),
            Some(f.popover[1]),
            "the fixture: the second Tab moved it"
        );
        assert_eq!(f.gained, Some(f.popover[1]), "on the frame it arrived");
    }

    /// A focus in the panel keeps walking the panel past an open card (Find, Colour review).
    /// flip: `holds` answers yes for a focus off the surface → fails, the popover took it.
    #[test]
    fn a_focus_in_the_panel_walks_the_panel_past_an_open_card() {
        let mut f = Fixture::new();
        f.idle(true);
        f.ctx.memory_mut(|m| m.request_focus(f.panel[0]));
        f.idle(true);
        f.frame(tab(false), true, false);
        f.idle(true);
        assert_eq!(f.focused(), Some(f.panel[1]));
    }

    /// With no surface open, `Tab` is egui's own walk through the panel.
    #[test]
    fn without_a_surface_tab_walks_the_panel() {
        let mut f = Fixture::new();
        f.idle(false);
        f.frame(tab(false), false, false);
        f.idle(false);
        assert_eq!(f.focused(), Some(f.panel[0]));
        f.frame(tab(false), false, false);
        f.idle(false);
        assert_eq!(f.focused(), Some(f.panel[1]));
    }

    /// A text session's `Tab` under an open popover stays the canvas's while nothing is focused.
    /// flip: drop `canvas_tab` from `begin`'s filter → fails, the popover's first control focused.
    #[test]
    fn the_canvas_keeps_its_tab_while_nothing_is_focused() {
        let mut f = Fixture::new();
        f.idle(true);
        f.frame(tab(false), true, true);
        f.idle(true);
        let focused = f.focused();
        assert!(
            focused.is_none_or(|id| !f.popover.contains(&id)),
            "{focused:?}"
        );
    }

    /// A pointer press hides the ring, and a click never focuses a button.
    #[test]
    fn the_pointer_never_shows_the_ring() {
        let mut f = Fixture::new();
        f.idle(true);
        f.frame(tab(false), true, false);
        f.idle(true);
        assert_eq!(f.rings(), 1, "the fixture shows a ring after Tab");
        let at = widget_rect(&f.ctx, f.popover[1])
            .expect("drawn")
            .rect
            .center();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        f.frame(vec![egui::Event::PointerMoved(at)], true, false);
        f.frame(vec![press(true)], true, false);
        f.frame(vec![press(false)], true, false);
        f.idle(true);
        assert_eq!(f.rings(), 0, "the press put the ring away");
        assert_ne!(
            f.focused(),
            Some(f.popover[1]),
            "and the click did not focus"
        );
    }

    /// A marked field's ↺ is the stop before its number, and `Enter` on it resets
    /// as a click does; an unmarked field's strip is no stop at all.
    #[test]
    fn the_keyboard_reaches_a_marked_fields_reset() {
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        // Whether the ↺ fired, and whether the digits hold the focus.
        let run = |marked: bool| {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let frame = |events: Vec<egui::Event>| {
                let mut out = (false, false);
                let _ = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let mark = marked.then_some(FieldMark { tip: "Reset" });
                        let mut v = 4.0;
                        let size = egui::vec2(120.0, CONTROL_H);
                        let (resp, reset) = value_field_marked(
                            ui,
                            size,
                            Prefix::Text("X"),
                            mark,
                            &mut v,
                            Scrub::whole(0.5),
                            |d| d,
                        );
                        let id = ui.ctx().memory(|m| m.focused());
                        let digits =
                            id.is_some_and(|id| egui::TextEdit::load_state(ui.ctx(), id).is_some());
                        out = (reset, digits && resp.has_focus());
                    },
                );
                out
            };
            frame(Vec::new());
            frame(vec![key(egui::Key::Tab)]);
            let landed = frame(Vec::new());
            let pressed = frame(vec![key(egui::Key::Enter)]);
            (landed, pressed, ctx.memory(|m| m.focused()).is_some())
        };

        let ((_, digits), (reset, _), focused) = run(true);
        assert!(
            focused && !digits,
            "marked: Tab lands on the ↺, not in the digits"
        );
        assert!(reset, "Enter on the ↺ resets");

        let ((_, digits), _, _) = run(false);
        assert!(digits, "unmarked: Tab goes straight to the digits");
    }

    /// A layer chip with a name longer than its row stays within the row, its
    /// name cut with an ellipsis; a short name is drawn whole.
    /// flip: `layer_chip` laying the name out unwrapped → fails at "within".
    #[test]
    fn a_long_layer_chip_stays_within_its_row() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let width = |name: &str| {
            let mut w = 0.0;
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(300.0);
                let chip = LayerChip {
                    name,
                    removable: true,
                    ..Default::default()
                };
                w = layer_chip(ui, chip).resp.rect.width();
            });
            w
        };
        let long = "Pricing card / Enterprise / ".repeat(20);
        assert!(width(&long) <= 300.0, "within: {}", width(&long));
        assert!(width("Card") < 120.0);
    }

    /// A value field being typed in wears one typing edge, the row's.
    /// flip: `value_field_f64_marked` paints its own `typing_edge` again → fails at "one".
    #[test]
    fn a_typed_value_field_wears_one_typing_edge() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let frame = |events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_ui(raw, |ui| {
                let mut v = 4.0;
                let size = egui::vec2(120.0, CONTROL_H);
                let _ = value_field(
                    ui,
                    size,
                    Prefix::Text("X"),
                    &mut v,
                    Scrub::whole(0.5),
                    |d| d,
                );
            })
        };
        frame(Vec::new());
        frame(vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        let out = frame(Vec::new());
        let mut edges = 0;
        let mut count = |s: &egui::Shape| {
            if let egui::Shape::Rect(r) = s
                && r.stroke.color == color::accent_700()
            {
                edges += 1;
            }
        };
        for c in &out.shapes {
            match &c.shape {
                egui::Shape::Vec(v) => v.iter().for_each(&mut count),
                s => count(s),
            }
        }
        assert_eq!(edges, 1, "one");
    }

    /// `12.5` typed into a bare or badge field over an `f32` alpha lands as 12.5:
    /// the field is handed back what it held, not the hair-off value the alpha
    /// reads back as, so egui keeps the typed decimal point.
    /// flip: `bare_drag_value_parsed` / `badge_field` skipping `hold_typed` →
    /// fails at "the decimal point survives".
    #[test]
    fn a_typed_decimal_survives_an_f32_round_trip() {
        for what in ["bare_drag_value", "badge_field"] {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let mut alpha = 0.0_f32;
            let mut frame = |events: Vec<egui::Event>| {
                let raw = egui::RawInput {
                    events,
                    ..Default::default()
                };
                let _ = ctx.run_ui(raw, |ui| {
                    let mut pct = f64::from(alpha) * 100.0;
                    match what {
                        "bare_drag_value" => {
                            field_row(ui, egui::vec2(120.0, CONTROL_H), |ui| {
                                bare_drag_value(ui, &mut pct, |d| {
                                    d.range(0.0..=100.0).max_decimals(0).suffix("%")
                                })
                            });
                        }
                        _ => {
                            let scrub = Scrub::whole(0.5).range(0.0..=100.0);
                            badge_field(ui, "A", 120.0, &mut pct, scrub, |d| {
                                d.max_decimals(0).suffix("%")
                            });
                        }
                    }
                    alpha = (pct / 100.0) as f32;
                });
            };
            frame(Vec::new());
            frame(vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            for c in ["1", "2", ".", "5"] {
                frame(vec![egui::Event::Text(c.into())]);
                frame(Vec::new());
            }
            frame(vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            frame(Vec::new());
            assert!(
                (alpha - 0.125).abs() < 1e-4,
                "{what}: the decimal point survives: {alpha}"
            );
        }
    }

    /// A refused `text_field_glyph` typed in keeps the error ring and no typing
    /// edge; an accepted one wears the edge.
    /// flip: `text_field_glyph` passing `framed_row` an edge on a refused field
    /// → fails at "no typing edge over the ring".
    #[test]
    fn a_refused_glyph_field_keeps_its_ring_while_typed_in() {
        let draw = |ui: &mut egui::Ui, refused: bool| {
            let mut text = "nope".to_string();
            let size = egui::vec2(160.0, CONTROL_H);
            let field = GlyphField {
                refused,
                ..GlyphField::new("@", "")
            };
            let _ = text_field_glyph(ui, size, &mut text, field);
        };
        assert_eq!(
            edges_and_rings(false, draw),
            (1, 0),
            "the control: focused and wearing the edge"
        );
        let (edges, rings) = edges_and_rings(true, draw);
        assert_eq!(rings, 1, "the error ring");
        assert_eq!(edges, 0, "no typing edge over the ring");
    }

    /// A refused `refusable_field` typed in wears the error ring its doc
    /// promises, not the typing edge; an accepted one wears the edge.
    /// flip: `refusable_field_at` building its row with `field_frame()`'s own
    /// stroke → fails at "the error ring".
    #[test]
    fn a_refused_field_wears_its_ring_while_typed_in() {
        let draw = |ui: &mut egui::Ui, refused: bool| {
            let mut text = "nope".to_string();
            let size = egui::vec2(160.0, CONTROL_H);
            let why = refused.then_some("Not a web address");
            let _ = refusable_field(ui, size, &mut text, "", why);
        };
        assert_eq!(
            edges_and_rings(false, draw),
            (1, 0),
            "the control: focused and wearing the edge"
        );
        let (edges, rings) = edges_and_rings(true, draw);
        assert_eq!(rings, 1, "the error ring");
        assert_eq!(edges, 0, "no typing edge over the ring");
    }

    /// The typing edges and error rings a field `draw` paints once Tab has
    /// focused it.
    fn edges_and_rings(refused: bool, draw: impl Fn(&mut egui::Ui, bool)) -> (usize, usize) {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let frame = |events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_ui(raw, |ui| draw(ui, refused))
        };
        frame(Vec::new());
        frame(vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        let out = frame(Vec::new());
        let (mut edges, mut rings) = (0, 0);
        let mut count = |s: &egui::Shape| {
            if let egui::Shape::Rect(r) = s {
                if r.stroke.color == color::accent_700() {
                    edges += 1;
                }
                if r.stroke == refused_stroke() {
                    rings += 1;
                }
            }
        };
        for c in &out.shapes {
            match &c.shape {
                egui::Shape::Vec(v) => v.iter().for_each(&mut count),
                s => count(s),
            }
        }
        (edges, rings)
    }

    /// A card floating over chrome has an opaque hairline in both themes: egui
    /// paints a frame's stroke beside its fill, so a translucent one shows the
    /// fields under a dropdown as light ticks on its edge.
    /// flip: `theme::apply` setting `window_stroke` to bare `divider()` → fails
    /// at "egui's popups".
    #[test]
    fn a_floating_cards_hairline_is_opaque() {
        use crate::theme::color::Theme;
        for theme in [Theme::Dark, Theme::Light] {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            theme::apply(&ctx, theme);
            let window = ctx.global_style().visuals.window_stroke.color;
            for (what, c) in [
                ("egui's popups", window),
                ("menu_frame", menu_frame(MENU_PAD).stroke.color),
                ("card_frame", card_frame().stroke.color),
                ("hover_card_frame", hover_card_frame().stroke.color),
            ] {
                assert_eq!(c.a(), 255, "{what}, {theme:?}: {c:?}");
            }
        }
    }

    /// egui's own popup frame rounds, pads and outlines as `menu_frame` does, in
    /// both themes, so a dropdown's list and a menu beside it match.
    /// flip: `install_style_into` without `menu_corner_radius` → fails at
    /// "corner"; `window_stroke` on the card's hairline → fails at "hairline".
    #[test]
    fn egui_popups_round_and_pad_as_a_menu() {
        use crate::theme::color::Theme;
        for theme in [Theme::Dark, Theme::Light] {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            theme::apply(&ctx, theme);
            let popup = egui::Frame::popup(&ctx.global_style());
            let menu = menu_frame(MENU_PAD);
            assert_eq!(popup.corner_radius, menu.corner_radius, "corner");
            assert_eq!(popup.inner_margin, menu.inner_margin, "pad");
            assert_eq!(popup.shadow, menu.shadow, "shadow");
            assert_eq!(popup.stroke, menu.stroke, "hairline, {theme:?}");
        }
    }

    /// A draft lives while its field asks for it every pass, is dropped once a
    /// pass goes by unasked, whichever field asks next, and a refused one stays.
    /// flip: `Draft::live` without its missed-pass drop → fails at "dropped".
    #[test]
    fn a_draft_lives_only_while_its_field_is_drawn() {
        let ctx = crate::theme::test_context();
        let pass = |ctx: &egui::Context| {
            let _ = ctx.run_ui(Default::default(), |_| {});
        };
        let mut slot = Some(Draft::<u32>::new(&ctx, 1, "typed".into()));
        pass(&ctx);
        assert!(
            Draft::live(&mut slot, &ctx, 1).is_some(),
            "kept while drawn"
        );
        assert!(Draft::live(&mut slot, &ctx, 2).is_none(), "another key's");
        pass(&ctx);
        pass(&ctx);
        assert!(Draft::live(&mut slot, &ctx, 2).is_none());
        assert!(slot.is_none(), "dropped after a missed pass");

        let mut slot = Some(Draft::<u32>::new(&ctx, 1, "bad".into()).refuse(()));
        pass(&ctx);
        pass(&ctx);
        assert!(
            Draft::live(&mut slot, &ctx, 1).is_some(),
            "a refused one stays"
        );
    }

    /// A focused slider steps on `←`/`→` (a hundredth, a tenth with `Shift`) and keeps the focus.
    #[test]
    fn a_focused_slider_steps_on_the_arrows_and_keeps_the_focus() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut value = 500.0_f64;
        let frame = |value: &mut f64, events: Vec<egui::Event>, shift: bool| {
            let mut id = None;
            let _ = ctx.run_ui(
                crate::input::with_modifiers(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    match shift {
                        true => egui::Modifiers::SHIFT,
                        false => egui::Modifiers::NONE,
                    },
                ),
                |ui| {
                    let resp = ui.horizontal(|ui| {
                        let resp = slider(ui, 200.0, value, 100.0..=900.0);
                        // A neighbour to the right, for egui's arrow walk to reach.
                        let _ = field_button(ui, icon::X, 28.0, FieldButton::Off);
                        resp
                    });
                    id = Some(resp.inner.id);
                },
            );
            id.expect("drawn")
        };
        let right = |shift: bool| egui::Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: match shift {
                true => egui::Modifiers::SHIFT,
                false => egui::Modifiers::NONE,
            },
        };
        let slider_id = frame(&mut value, Vec::new(), false);
        ctx.memory_mut(|m| m.request_focus(slider_id));
        frame(&mut value, Vec::new(), false);
        frame(&mut value, vec![right(false)], false);
        frame(&mut value, vec![right(true)], true);
        frame(&mut value, Vec::new(), false);
        assert_eq!(value, 588.0, "8 for →, 80 for Shift+→ over a range of 800");
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(slider_id),
            "the arrows stayed its"
        );
    }

    /// `Shift+F10` on a focused slider is a right-click, which moves no value.
    /// flip: `primary_press_pos` returns any button's position → fails at "unmoved".
    #[test]
    fn shift_f10_on_a_focused_slider_leaves_its_value() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut value = 100.0_f64;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let frame = |value: &mut f64, mut raw: egui::RawInput| {
            raw.screen_rect = Some(screen);
            let mut out = None;
            let _ = ctx.run_ui(raw, |ui| {
                let resp = slider(ui, 200.0, value, 100.0..=900.0);
                out = Some((resp.id, resp.secondary_clicked()));
            });
            out.expect("drawn")
        };
        let (id, _) = frame(&mut value, Default::default());
        ctx.memory_mut(|m| m.request_focus(id));
        frame(&mut value, Default::default());
        let mut raw = crate::input::with_modifiers(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F10,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::SHIFT,
                }],
                ..Default::default()
            },
            egui::Modifiers::SHIFT,
        );
        menu_key_as_right_click(&ctx, &mut raw);
        let (_, right) = frame(&mut value, raw);
        assert!(right, "the key reached the slider as a right-click");
        assert_eq!(value, 100.0, "unmoved");
    }

    /// `Alt+↓` on a focused split button opens its choices, as its caret does; `↓`
    /// alone does not.
    /// flip: `split_button` dropping `|| alt_down` → fails at "Alt+↓ opens".
    #[test]
    fn alt_down_on_a_focused_split_button_opens_its_choices() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let frame = |events: Vec<egui::Event>, alt: bool| {
            let mut out = None;
            let raw = crate::input::with_modifiers(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                match alt {
                    true => egui::Modifiers::ALT,
                    false => egui::Modifiers::NONE,
                },
            );
            let _ = ctx.run_ui(raw, |ui| {
                let b = split_button(ui, "Merge", CONTROL_H, true);
                out = Some((b.resp.id, b.caret));
            });
            out.expect("drawn")
        };
        let down = |alt: bool| egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: match alt {
                true => egui::Modifiers::ALT,
                false => egui::Modifiers::NONE,
            },
        };
        let (id, _) = frame(Vec::new(), false);
        ctx.memory_mut(|m| m.request_focus(id));
        frame(Vec::new(), false);
        assert!(!frame(vec![down(false)], false).1, "↓ alone does not");
        ctx.memory_mut(|m| m.request_focus(id));
        frame(Vec::new(), false);
        assert!(frame(vec![down(true)], true).1, "Alt+↓ opens");
    }

    /// A scroll area of tab stops brings the control `Tab` reaches into view, once:
    /// scrolled away again, the focused control is left where the person put it.
    /// flip: `keep_focus_in_view` without its once-per-focus check → fails at "left
    /// where it was scrolled".
    #[test]
    fn a_tabbed_to_control_is_scrolled_into_view_once() {
        let mut f = Fixture::new();
        let frame = |f: &mut Fixture, events: Vec<egui::Event>, offset: Option<f32>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let mut at = 0.0;
            let _ = f.ctx.run_ui(input, |ui| {
                let _focus = KeyboardFocus::begin(ui.ctx(), false);
                let mut area = egui::ScrollArea::vertical().max_height(100.0);
                if let Some(y) = offset {
                    area = area.vertical_scroll_offset(y);
                }
                at = area
                    .show(ui, |ui| {
                        for _ in 0..12 {
                            let _ = field_button(ui, icon::X, 28.0, FieldButton::Off);
                        }
                        keep_focus_in_view(ui);
                    })
                    .state
                    .clamped_offset()
                    .y;
            });
            at
        };
        frame(&mut f, Vec::new(), None);
        for _ in 0..12 {
            frame(&mut f, tab(false), None);
            frame(&mut f, Vec::new(), None);
        }
        let moved = frame(&mut f, Vec::new(), None);
        assert!(f.focused().is_some(), "the fixture: Tab reached the list");
        assert!(moved > 200.0, "scrolled to the last: {moved}");
        frame(&mut f, Vec::new(), Some(0.0));
        frame(&mut f, Vec::new(), None);
        let back = frame(&mut f, Vec::new(), None);
        assert_eq!(back, 0.0, "left where it was scrolled");
    }

    /// `Shift+F10` on a focused button is a right-click on it, and the ring stays.
    /// flip: `menu_key_as_right_click` returns before the splice → fails at "a
    /// right-click".
    #[test]
    fn shift_f10_right_clicks_the_focused_control() {
        let mut f = Fixture::new();
        f.idle(true);
        f.frame(tab(false), true, false);
        f.idle(true);
        assert_eq!(
            f.focused(),
            Some(f.popover[0]),
            "the fixture focuses a button"
        );
        let mut raw = crate::input::with_modifiers(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events: vec![egui::Event::Key {
                    key: egui::Key::F10,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::SHIFT,
                }],
                ..Default::default()
            },
            egui::Modifiers::SHIFT,
        );
        menu_key_as_right_click(&f.ctx, &mut raw);
        let mut right = false;
        let out = f.ctx.run_ui(raw, |ui| {
            let _focus = KeyboardFocus::begin(ui.ctx(), false);
            egui::Area::new(egui::Id::unique("popover"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(400.0, 100.0))
                .show(ui.ctx(), |ui| {
                    hold_tab(ui);
                    right = field_button(ui, icon::X, 28.0, FieldButton::Off).secondary_clicked();
                    for _ in 0..2 {
                        let _ = field_button(ui, icon::X, 28.0, FieldButton::Off);
                    }
                });
        });
        f.shapes = out.shapes;
        assert!(right, "a right-click on the focused button");
        assert!(
            focus_visible(&f.ctx),
            "and the keyed press left the ring up"
        );
    }
}

#[cfg(test)]
mod double_click_tests {
    //! `ui::double_clicked`'s counting, with egui's own answer beside it as the control.

    use super::double_clicked;

    const AREA: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(400.0, 300.0),
    };

    /// One pass with `events` over a widget covering the area: ours, then egui's `Response::double_clicked`.
    fn pass(ctx: &egui::Context, events: Vec<egui::Event>) -> (bool, bool) {
        let mut out = (false, false);
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(AREA),
                events,
                ..Default::default()
            },
            |ui| {
                let resp = ui.interact(AREA, egui::Id::unique("probe"), egui::Sense::click());
                out = (double_clicked(ui, &resp), resp.double_clicked());
            },
        );
        out
    }

    /// A click at `at`, a pass per event; what the release pass answered.
    fn click(ctx: &egui::Context, at: egui::Pos2) -> (bool, bool) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        pass(ctx, vec![egui::Event::PointerMoved(at)]);
        pass(ctx, vec![button(true)]);
        pass(ctx, vec![button(false)])
    }

    /// A double is the click before, near and soon; a third click is single, and a click then a fast pair elsewhere is a double (egui says no).
    ///
    /// flip: dropping the `!l.double` term from the chain → fails "a third click on one spot is a single one".
    #[test]
    fn a_double_click_is_the_click_before_near_and_soon() {
        let ctx = crate::theme::test_context();
        let _ = ctx.run_ui(Default::default(), |_| {});
        pass(&ctx, Vec::new());
        let (a, b) = (egui::pos2(50.0, 50.0), egui::pos2(300.0, 200.0));
        assert!(!click(&ctx, a).0, "a first click is a single one");
        assert_eq!(
            click(&ctx, a),
            (true, true),
            "a fast second on the spot is a double"
        );
        assert!(
            !click(&ctx, a).0,
            "a third click on one spot is a single one"
        );
        assert!(click(&ctx, a).0, "and a fourth starts the next double");

        // Clear of every window, then a click at A and a fast pair at B.
        for _ in 0..60 {
            pass(&ctx, Vec::new());
        }
        click(&ctx, a);
        assert!(!click(&ctx, b).0, "a click elsewhere starts a fresh chain");
        assert_eq!(
            click(&ctx, b),
            (true, false),
            "the pair at B is a double — and egui, counting it a triple off the click \
             at A, says no: the quirk this function exists for"
        );

        // Slower than the delay: two singles.
        for _ in 0..60 {
            pass(&ctx, Vec::new());
        }
        click(&ctx, a);
        for _ in 0..30 {
            pass(&ctx, Vec::new());
        }
        assert!(!click(&ctx, a).0, "half a second apart is two clicks");
    }
}
