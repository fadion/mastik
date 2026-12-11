//! Who owns the pointer on the canvas: one ladder, in the press's order, that the
//! press routing (`normal_mode_input`) and the cursor (`canvas_pointer`) both read.

use super::*;

/// What a press at the pointer goes to, in the order the press asks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Owner {
    /// A mirror axis's pill. Its own widget sits over the canvas and takes the
    /// press before any of the canvas's rungs see it.
    Mirror(crate::tools::mirror::Grip),
    /// An armed eyedropper: every press an armed pan does not take.
    Dropper,
    /// A command waiting for a layer: a click takes one.
    Picker(Picker),
    /// An open envelope, so the selection it wraps cannot change under it.
    Warp,
    /// A ruler bar, a guide line under a selecting tool, or a guide in flight.
    Guide,
    Pen,
    Pencil,
    Builder,
    Knife,
    Node,
    ImageEdit,
    /// An armed pan from rest (Space, the Hand tool, a middle or right drag), or
    /// one in flight.
    Pan,
    /// The selection chrome, under a tool that acts on it.
    Handle(Chrome),
    /// The tool's own press: create, select, move, marquee.
    Tool,
}

/// Which command [`Owner::Picker`] is waiting for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Picker {
    Blend,
    Pattern,
    Brush,
}

/// The selection chrome under a point, in `begin_select_drag`'s order.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Chrome {
    Pivot,
    Link,
    Ghost,
    ProtoMark,
    Gradient,
    Mesh,
    Width,
    SetPlus,
    Shape(crate::overlays::shape_handles::Grab),
    LineEnd,
    Rail,
    Box(Armed),
    Spacing(NodeId, crate::overlays::spacing::BandKind),
    Loose(crate::overlays::loose_spacing::Grab),
}

impl MastikApp {
    /// Whether a pan is armed: Space in normal mode, the Hand tool, a middle drag,
    /// or a right drag under *Right-click to pan*.
    pub(super) fn pan_armed(&self, ui: &egui::Ui, resp: &egui::Response) -> bool {
        (space_down(ui) && self.doc_now.mode == Mode::Normal)
            || self.tool == Tool::Hand
            || resp.dragged_by(egui::PointerButton::Middle)
            || self.right_pan(resp)
    }

    /// The point the owner is asked at: the held press's origin, else the pointer.
    /// A press is decided where it landed, not past egui's drag threshold.
    pub(super) fn owner_point(&self, ui: &egui::Ui, resp: &egui::Response) -> Option<egui::Pos2> {
        ui.input(|i| i.pointer.press_origin())
            .or(resp.hover_pos())
            .or(resp.interact_pointer_pos())
    }

    /// Who a press at the pointer goes to, in the press's order.
    pub(super) fn pointer_owner(
        &self,
        ui: &egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
        handles: &Option<Handles>,
    ) -> Owner {
        if let Some(grip) = self.grip_owner(ui, resp) {
            return Owner::Mirror(grip);
        }
        let free = self.free_of_pan(ui, resp);
        if free {
            if self.dropper_armed().is_some() {
                return Owner::Dropper;
            }
            if self.blend_picking() {
                return Owner::Picker(Picker::Blend);
            }
            if self.pattern_picking() {
                return Owner::Picker(Picker::Pattern);
            }
            if self.brush_picking() {
                return Owner::Picker(Picker::Brush);
            }
            if self.warp.is_some() {
                return Owner::Warp;
            }
        }
        let at = self.owner_point(ui, resp);
        let skewing = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
        let chrome = at.and_then(|p| self.chrome_at(p, rect, ppp, handles, skewing));
        // A guide in flight keeps the pointer under Space, so its release lands it.
        let guide_held = matches!(self.doc_now.drag, Drag::Guide(_));
        if guide_held || (free && self.guide_owns(at, chrome.is_some(), resp, rect, ppp)) {
            return Owner::Guide;
        }
        self.tool_owner(ui, resp, at, chrome, handles)
    }

    /// The owner past the guides: the tool's own gesture, an armed pan, the
    /// chrome, or the tool's plain press. [`Self::pointer_owner`]'s tail, which
    /// the press asks again when a guide owner took no press.
    pub(super) fn tool_owner(
        &self,
        ui: &egui::Ui,
        resp: &egui::Response,
        at: Option<egui::Pos2>,
        chrome: Option<Chrome>,
        handles: &Option<Handles>,
    ) -> Owner {
        let free = self.free_of_pan(ui, resp);
        // A path in flight owns the pointer whichever tool armed it, so this
        // sits ahead of the node tool's arm. A handle being pulled keeps it under
        // Space, or the release goes unseen and the handle follows the hover.
        let pulling = self.doc_now.pen.as_ref().is_some_and(|p| p.shaping)
            || matches!(self.doc_now.drag, Drag::PenPoint { .. });
        if (self.tool == Tool::Pen || self.doc_now.pen.is_some()) && (pulling || free) {
            return Owner::Pen;
        }
        // A stroke in flight keeps the pencil's input under Space too, or its
        // release would go unseen and the trail follow the hover.
        if self.tool == Tool::Pencil && (self.doc_now.pencil.is_some() || free) {
            return Owner::Pencil;
        }
        if self.tool == Tool::ShapeBuilder && (self.doc_now.builder.is_some() || free) {
            return Owner::Builder;
        }
        if self.tool == Tool::Knife && (self.knife.is_some() || free) {
            return Owner::Knife;
        }
        // So do a point drag and a crop drag: their own input commits the release.
        let points_held = matches!(
            self.doc_now.drag,
            Drag::Points { .. }
                | Drag::Handle { .. }
                | Drag::Segment { .. }
                | Drag::PointBox { .. }
                | Drag::PointRotate { .. }
                | Drag::Marquee { .. }
        );
        if self.tool == Tool::Node && (points_held || free) {
            return Owner::Node;
        }
        let crop_held = matches!(
            self.doc_now.drag,
            Drag::CropPan { .. } | Drag::CropResize { .. }
        );
        if self.tool == Tool::ImageEdit && (crop_held || free) {
            return Owner::ImageEdit;
        }
        // Mid-gesture an armed pan waits: the gesture keeps the pointer.
        let resting = self.doc_now.drag.is_none();
        if matches!(self.doc_now.drag, Drag::Pan) || (resting && self.pan_armed(ui, resp)) {
            return Owner::Pan;
        }
        // The Slice tool stays armed over the slice it just cut, whose handles
        // show: a press on one resizes it rather than cutting another.
        let slice_handle = self.tool == Tool::Slice
            && at.is_some_and(|p| {
                handles
                    .as_ref()
                    .is_some_and(|h| h.armed(p, false).is_some())
            });
        if resting
            && (self.tool.selects() || slice_handle)
            && let Some(c) = chrome
        {
            return Owner::Handle(c);
        }
        Owner::Tool
    }

    /// No armed pan and none in flight: the rungs that yield to a pan may answer.
    fn free_of_pan(&self, ui: &egui::Ui, resp: &egui::Response) -> bool {
        !self.pan_armed(ui, resp) && !matches!(self.doc_now.drag, Drag::Pan)
    }

    /// The mirror pill that takes a press at the pointer, or the one being dragged.
    ///
    /// The pill pans under Space or a middle or right drag (`grip_pans`), and a
    /// gesture the canvas already holds keeps the pointer as it crosses one, to its
    /// release.
    fn grip_owner(
        &self,
        ui: &egui::Ui,
        resp: &egui::Response,
    ) -> Option<crate::tools::mirror::Grip> {
        if let Some(held) = self.mirror_grips.held {
            return Some(held);
        }
        let pans =
            space_down(ui) || resp.dragged_by(egui::PointerButton::Middle) || self.right_pan(resp);
        let canvas_holds = !self.doc_now.drag.is_none()
            || resp.is_pointer_button_down_on()
            || resp.drag_stopped()
            || self.doc_now.pen.as_ref().is_some_and(|p| p.shaping)
            || self.doc_now.pencil.is_some();
        if pans || canvas_holds {
            return None;
        }
        self.mirror_grip(
            ui.ctx()
                .pointer_interact_pos()
                .filter(|_| resp.contains_pointer()),
        )
    }

    /// Whether the guides take a press at `at`: a guide in flight, or at rest a
    /// ruler bar under any tool and a guide line under a selecting one — unless
    /// the selection chrome lies across it (`on_chrome`).
    fn guide_owns(
        &self,
        at: Option<egui::Pos2>,
        on_chrome: bool,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) -> bool {
        if matches!(self.doc_now.drag, Drag::Guide(_)) {
            return true;
        }
        if !self.doc_now.drag.is_none() || on_chrome || !resp.contains_pointer() {
            return false;
        }
        at.is_some_and(|p| {
            self.ruler_at(p, rect).is_some()
                || (self.selecting() && self.guide_at(p, rect, ppp).is_some())
        })
    }

    /// The selection chrome a press at `screen` would take, in
    /// [`Self::begin_select_drag`]'s order; `skewing` is Ctrl, which turns a side
    /// from a resize into a skew.
    pub(super) fn chrome_at(
        &self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
        handles: &Option<Handles>,
        skewing: bool,
    ) -> Option<Chrome> {
        if self.on_pivot(screen, rect, ppp).is_some() {
            return Some(Chrome::Pivot);
        }
        if self.link_knob_at(screen, rect, ppp).is_some() {
            return Some(Chrome::Link);
        }
        if self.ghost_at(screen) {
            return Some(Chrome::Ghost);
        }
        if self.proto_mark_at(screen).is_some() {
            return Some(Chrome::ProtoMark);
        }
        if self.gradient_claims(screen, rect, ppp) {
            return Some(Chrome::Gradient);
        }
        if self.mesh_claims(screen, rect, ppp) {
            return Some(Chrome::Mesh);
        }
        if self.width_claims(screen, rect, ppp) {
            return Some(Chrome::Width);
        }
        if self.set_plus_at(screen, rect, ppp).is_some() {
            return Some(Chrome::SetPlus);
        }
        if let Some(grab) = self.shape_handle_at(screen, rect, ppp) {
            return Some(Chrome::Shape(grab));
        }
        if self.line_ends(rect, ppp).is_some() && self.grab_line_end(screen, rect, ppp).is_some() {
            return Some(Chrome::LineEnd);
        }
        if self.grab_rail_handle(screen, rect, ppp).is_some() {
            return Some(Chrome::Rail);
        }
        if let Some(armed) = handles.as_ref().and_then(|h| h.armed(screen, skewing)) {
            return Some(Chrome::Box(armed));
        }
        if let Some((s, i)) = self.spacing_at(screen, rect, ppp) {
            return Some(Chrome::Spacing(s.id, s.bands[i].kind));
        }
        self.loose_at(screen, rect, ppp).map(Chrome::Loose)
    }

    /// The cursor over the chrome `chrome` at rest; `None` where the chrome's own
    /// cursor offers none (a locked selection's gradient), for the tool's to answer.
    pub(super) fn chrome_cursor(
        &self,
        chrome: Chrome,
        p: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
        handles: &Option<Handles>,
    ) -> Option<Pointer> {
        match chrome {
            Chrome::Pivot => Some((
                egui::CursorIcon::Move,
                Some(Bitmap::Arrow(Some(Badge::Pivot))),
            )),
            // A link dot or a placed overlay's ghost: the press drags it.
            Chrome::Link | Chrome::Ghost | Chrome::ProtoMark => Some(rest_cursor(self.tool)),
            Chrome::Gradient => self.gradient_cursor(Some(p), rect, ppp),
            Chrome::Mesh => self.mesh_cursor(Some(p), rect, ppp),
            Chrome::Width => self.width_cursor(Some(p), rect, ppp),
            // The plain arrow, since no control shows a pointing hand.
            Chrome::SetPlus => Some(arrow(None)),
            Chrome::Shape(grab) => self.shape_handle_cursor(Some(grab)),
            Chrome::LineEnd | Chrome::Rail => Some(handle_cursor(false)),
            Chrome::Box(armed) => {
                let h = handles.as_ref()?;
                Some(match armed {
                    Armed::Resize(handle) => resize_cursor(h.screen_direction(handle)),
                    Armed::Skew(handle) => skew_cursor(h.screen_tangent(handle)),
                    Armed::Rotate(handle) => (
                        egui::CursorIcon::Grab,
                        Some(Bitmap::Rotate(Turn::toward(h.screen_direction(handle)))),
                    ),
                })
            }
            Chrome::Spacing(id, band) => Some(self.spacing_cursor(id, band)),
            Chrome::Loose(grab) => self.loose_cursor(Some(grab)),
        }
    }
}
