//! [`DisplayNode`], a node as it should currently be shown, and the two session
//! reads that hand one out.

use super::*;

/// A node as it should currently be *shown*: the committed node with any live
/// gesture's override read through it.
///
/// Panels and overlays go through this instead of `Document`: reading the
/// document during a drag makes a control snap back to the committed value every
/// frame, which breaks accumulating gestures like a `DragValue`.
pub struct DisplayNode<'a> {
    node: &'a Node,
    over: Option<&'a NodeOverride>,
    /// The **used** kind — where container layout sized the node. `None` for
    /// [`EditorSession::committed_node`], which reports the value a commit is about
    /// to overwrite.
    used: Option<&'a NodeKind>,
    /// The layout with bound gaps and paddings resolved; `None` where nothing is
    /// bound or for [`EditorSession::committed_node`].
    drawn: Option<mastik_core::container::Display>,
    /// Whether the layer is shown, a bound visibility resolved.
    shown: bool,
    /// The opacity it draws at, a bound one resolved.
    opacity: f32,
}

impl<'a> DisplayNode<'a> {
    pub fn name(&self) -> &'a str {
        self.node.name()
    }
    pub fn locked(&self) -> bool {
        self.node.locked()
    }
    /// No override behind this one: clipping commits at once, so there is no
    /// pending version to read through.
    pub fn clip(&self) -> bool {
        self.node.clip()
    }
    /// No override behind this one either: the chain button commits on click.
    pub fn proportions_locked(&self) -> bool {
        self.node.proportions_locked()
    }
    /// The override's kind, then the used one, then the document's.
    ///
    /// **Shown, not typed**: edits compute from used geometry, and
    /// `build::keep_insets` turns a placement for a pinned layer into insets. A
    /// text's *mode* is the exception — stretching changes how it is drawn
    /// (`AutoHeight(w)`, `Fixed`) — so read it from the node
    /// (`tools::gesture_text_sizing`); a bake keeps it (`build::baked_ops`).
    pub fn kind(&self) -> &'a NodeKind {
        self.over
            .and_then(|o| o.kind.as_ref())
            .or(self.used)
            .unwrap_or_else(|| self.node.kind())
    }
    /// The kind the paint is stored against: a preview's kind, else the committed
    /// one, never layout's (`paint_box::drawn_paint`).
    pub fn stored_kind(&self) -> &'a NodeKind {
        self.over
            .and_then(|o| o.kind.as_ref())
            .unwrap_or_else(|| self.node.kind())
    }
    pub fn paint(&self) -> &'a Paint {
        self.over
            .and_then(|o| o.paint.as_ref())
            .unwrap_or_else(|| self.node.paint())
    }
    /// The opacity the layer draws at — a live preview's, else a bound one
    /// resolved, never the 0 a binding's literal holds.
    pub fn opacity(&self) -> f32 {
        self.over.and_then(|o| o.opacity).unwrap_or(self.opacity)
    }
    /// Whether the layer is shown — a bound visibility resolved, a live preview's
    /// included.
    pub fn visible(&self) -> bool {
        self.over.and_then(|o| o.visible).unwrap_or(self.shown)
    }
    /// The layer's insets inside its frame, a live inset scrub's included — **with
    /// an override behind it**, so a dragged field accumulates rather than snapping
    /// back each frame.
    pub fn insets(&self) -> mastik_core::Insets {
        self.over
            .and_then(|o| o.insets)
            .unwrap_or_else(|| *self.node.insets())
    }
    /// The layer's layout as a container, a live Container-card scrub's included —
    /// [`Self::insets`]' rule.
    ///
    /// **As laid out**: a bound gap or padding reads its variable's number, never
    /// the 0 its literal holds — the override's layout is stored resolved by the
    /// preview, the document's is resolved in `drawn`.
    pub fn display(&self) -> Option<mastik_core::container::Display> {
        self.over
            .and_then(|o| o.display.clone())
            .unwrap_or_else(|| self.drawn.clone().or_else(|| self.node.display().cloned()))
    }
    /// The layer's layout-item properties, a live Item-card scrub's included —
    /// [`Self::insets`]' rule.
    pub fn item(&self) -> mastik_core::container::LayoutItem {
        self.over
            .and_then(|o| o.item)
            .unwrap_or_else(|| *self.node.item())
    }
    /// The layer's effect stack (§5.3a).
    ///
    /// **With an override behind it, unlike `clip` and `proportions_locked`**:
    /// every number in an effect popover is scrubbable and needs a live preview,
    /// which is why `RenderOverrides` carries `SetEffects`.
    pub fn effects(&self) -> &'a [mastik_core::Keyed<mastik_core::Effect>] {
        self.over
            .and_then(|o| o.effects.as_deref())
            .unwrap_or_else(|| self.node.effects())
    }
}

impl EditorSession {
    /// A read-through view of a node that reflects any live gesture.
    ///
    /// Panels must read through this rather than the document, or their
    /// controls snap back to the committed value on every frame of a drag.
    pub fn display_node(&self, id: NodeId) -> Option<DisplayNode<'_>> {
        let node = self.doc.get(id)?;
        Some(DisplayNode {
            node,
            over: self.overrides.get(id),
            used: Some(self.resolved.used_kind_of(node)),
            drawn: match self.doc.resolved_display(id) {
                Some(std::borrow::Cow::Owned(d)) => Some(d),
                _ => None,
            },
            shown: self.doc.shown(id),
            opacity: self.doc.drawn_opacity(id),
        })
    }

    /// [`Self::display_node`]'s twin over the **committed** document, ignoring any
    /// preview.
    ///
    /// For the one caller that must not see its own preview: a *commit* compares the
    /// value it is about to write against the one already there, and reading that
    /// through the override compares an edit against a preview of itself. Clearing
    /// the preview first is wrong: it may belong to a **live text session**
    /// ([`Self::set_session_preview`]), and clearing it takes uncommitted text off
    /// the canvas.
    pub fn committed_node(&self, id: NodeId) -> Option<DisplayNode<'_>> {
        let node = self.doc.get(id)?;
        Some(DisplayNode {
            node,
            over: None,
            used: None,
            drawn: None,
            // What shows, not the literal: a binding is not a preview.
            shown: self.doc.shown(id),
            opacity: self.doc.drawn_opacity(id),
        })
    }
}
