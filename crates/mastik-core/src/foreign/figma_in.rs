//! Figma import: a file read through Figma's REST API into a new document — its
//! pages, frames, shapes, text, components and styles as Mastik's own.
//!
//! The app fetches; this reads what it fetched, through [`Archive`]:
//! `file.json` is `GET /v1/files/:key?geometry=paths`, and `images/<ref>` each
//! picture an image fill names. Mastik never reads Figma's `.fig` binary.
//!
//! A node's `relativeTransform` places it in its parent — a group or a boolean
//! included, unlike the Plugin API, which places their children in the frame
//! holding them — so each node's place on the page is its parent's times its own.
//!
//! An instance's nodes carry ids `I<instance>;<source>`, the source being the
//! node of the component it copies; that is Mastik's link. An instance whose every
//! node finds its source is linked whole; any other is kept as plain layers.

use crate::effect::{Effect, EffectKind, Shadow};
use crate::export::{ExportFormat, ExportScale, ExportSpec};
pub use crate::foreign::Read;
use crate::foreign::{
    Archive, EXPORT_FORMATS, EXPORT_NAMES, FRAMES_UNDER_BARS, MAIN_MISSING, MAIN_UNMATCHED, Names,
    Part, Row, Session, arr, b_of, num, str_of, utf16_to_bytes,
};
use crate::id::{IdSource, NodeId};
use crate::image::ImageSink;
use crate::image::{GradientBrush, ImageFit, ImageId, image_brush};
use crate::item::keyed_by_position;
use crate::kurbo::{Affine, BezPath, Point, RoundedRectRadii, Size, Vec2};
use crate::node::{BlendMode, BoolOp, EllipseArc, Fill, FillRule, NodeKind, Stroke, StrokeAlign};
use crate::op::{OpError, Operation};
use crate::peniko::{self, Color};
use crate::style::{Style, StyleId, StyleSlot, StyleValue};
use crate::typography::{
    CharAttr, CharSpans, Decoration, Length, ParaSpans, ParagraphStyle, TextAlign, TextCase,
    TextStyle,
};
use crate::variable::BrushSource;
use crate::{BlockStyle, TextSizing, VerticalAlign};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value;

/// Whether a Figma node of `kind` is read as a frame.
fn is_frame(kind: &str) -> bool {
    matches!(
        kind,
        "FRAME" | "COMPONENT" | "COMPONENT_SET" | "INSTANCE" | "SECTION"
    )
}

/// Why a fetched file could not be read at all.
#[derive(Debug, thiserror::Error)]
pub enum FigmaError {
    #[error("Figma sent no file")]
    NoFile,
    #[error("Figma sent something other than a file: {0}")]
    Json(String),
    #[error("the file has no pages")]
    NoPages,
    #[error("the document did not build: {0}")]
    Build(#[from] OpError),
}

/// The file key in a `figma.com` link — `/design/<key>/…`, `/file/<key>/…`, or a
/// branch's `/design/<key>/branch/<branch key>/…`, which is read as the branch.
pub fn file_key(link: &str) -> Option<String> {
    let rest = link.trim();
    let rest = rest
        .strip_prefix("https://")
        .or_else(|| rest.strip_prefix("http://"))
        .unwrap_or(rest);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let path = rest.strip_prefix("figma.com/")?;
    let mut parts = path.split(['/', '?', '#']);
    let kind = parts.next()?;
    if !matches!(kind, "design" | "file" | "proto" | "board") {
        return None;
    }
    let key = parts.next()?;
    let key = match (parts.next(), parts.next()) {
        (Some("branch"), Some(branch)) => branch,
        _ => key,
    };
    let valid = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric());
    valid.then(|| key.to_owned())
}

/// The entry the app adds beside what it fetched: a JSON object of the default
/// optical size (`opsz`) of each family it knows of, by lowercased name. The file
/// is read in a process that holds no face but Inter's.
pub const OPTICAL_SIZES: &str = "optical-sizes.json";

/// Read a fetched Figma file into a new document, minting from `ids` and handing
/// pictures to `images`.
pub fn read(
    archive: &mut dyn Archive,
    ids: &mut IdSource,
    images: &mut dyn ImageSink,
) -> Result<Read, FigmaError> {
    let bytes = archive.entry("file.json").ok_or(FigmaError::NoFile)?;
    let file: Value =
        serde_json::from_slice(&bytes).map_err(|e| FigmaError::Json(e.to_string()))?;
    let pages = file
        .get("document")
        .map(|d| arr(d, "children").to_vec())
        .unwrap_or_default();
    if pages.is_empty() {
        return Err(FigmaError::NoPages);
    }
    let optical = archive
        .entry(OPTICAL_SIZES)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let first = ids.mint();
    let mut b = Builder {
        session: Session::new(first, ids, archive, images),
        nodes: FxHashMap::default(),
        mains: FxHashSet::default(),
        instances: Vec::new(),
        shows: FxHashMap::default(),
        parts: FxHashMap::default(),
        style_names: file
            .get("styles")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(id, s)| (id.clone(), str_of(s, "name").to_owned()))
                    .collect()
            })
            .unwrap_or_default(),
        styles: FxHashMap::default(),
        taken: Names::default(),
        pending_type: None,
        links: Vec::new(),
        barred: false,
        optical,
    };
    let mut flows = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        let id = if i == 0 { first } else { b.session.ids.mint() };
        b.session.tally.page = Some(id);
        let name = str_of(page, "name").to_owned();
        if i == 0 {
            b.session.push(Operation::SetName { id, name });
        } else {
            b.session.push(Operation::AddPage {
                id,
                index: i,
                name,
                ground: None,
                draft: false,
                modes: Vec::new(),
                flows: Vec::new(),
                play: Default::default(),
            });
        }
        if let Some(bg) = page.get("backgroundColor") {
            b.session.push(Operation::SetPageGround {
                id,
                ground: Some(colour(bg).with_alpha(1.0)),
            });
        }
        let mut at = 0;
        for child in arr(page, "children") {
            if b.node(child, id, at, Affine::IDENTITY, None) {
                at += 1;
            }
        }
        let starts: Vec<(String, String)> = arr(page, "flowStartingPoints")
            .iter()
            .map(|f| (str_of(f, "name").to_owned(), str_of(f, "nodeId").to_owned()))
            .collect();
        flows.push((id, starts));
    }
    b.session.tally.page = None;
    // Once every node is made, so a link to a later frame finds it.
    let links = std::mem::take(&mut b.links);
    let reactions = crate::foreign::prototype_in::reaction_ops(
        links,
        &b.nodes,
        b.session.ids,
        &mut b.session.tally,
    );
    b.session.ops.extend(reactions);
    for (page, starts) in flows {
        if let Some(op) =
            crate::foreign::prototype_in::flow_op(page, &starts, &b.nodes, b.session.ids)
        {
            b.session.ops.push(op);
        }
    }
    let ops = std::mem::take(&mut b.session.ops);
    b.session.commit(ops)?;
    b.components()?;
    Ok(b.session.into_read(str_of(&file, "name").to_owned()))
}

/// An instance: its root's node and Figma id, the component it shows, and each
/// of its nodes with its own Figma id.
struct Instance {
    root: NodeId,
    fid: String,
    component: String,
    copies: Vec<(NodeId, String)>,
    /// A copy inside another instance: its root is linked as that instance's
    /// copy, to the nested instance it copies, never straight to its main.
    nested: bool,
}

/// A style, made from the first node that uses it, with the values a later user
/// must still show to be bound to it.
enum Made {
    Fills(StyleId, Vec<Fill>),
    Strokes(StyleId, Vec<Stroke>),
    Effects(StyleId, Vec<Effect>),
    Text(StyleId, Box<TextStyle>),
}

struct Builder<'a> {
    session: Session<'a>,
    /// Figma node id → the node made for it.
    nodes: FxHashMap<String, NodeId>,
    mains: FxHashSet<String>,
    instances: Vec<Instance>,
    /// Every instance's Figma id → the component it shows, so a nested one
    /// swapped to another component is told apart from the copy it sits in.
    shows: FxHashMap<String, String>,
    /// A filled open path's group → its fill and stroke, linked part to part
    /// when the group is an instance's copy.
    parts: FxHashMap<NodeId, [NodeId; 2]>,
    style_names: FxHashMap<String, String>,
    styles: FxHashMap<String, Made>,
    /// Style names given out, by slot.
    taken: Names<StyleSlot>,
    /// The text style the text node about to be made is bound to, found while
    /// its kind was read and written once the node exists.
    pending_type: Option<StyleId>,
    /// Each node's prototype links, made reactions once every node is made.
    links: Vec<(NodeId, Vec<crate::foreign::prototype_in::Link>)>,
    /// Whether the node being read sits under a boolean or a mask, where a
    /// frame may not go.
    barred: bool,
    optical: OpticalSizes,
}

impl Builder<'_> {
    /// One node and what it holds. `parent_world` is the place on the page of the
    /// node it hangs under, and `inst` the innermost instance it sits in, by index.
    /// Answers whether a node was made: a layer left out takes no index, so its
    /// later siblings never point past their parent's children.
    fn node(
        &mut self,
        n: &Value,
        parent: NodeId,
        index: usize,
        parent_world: Affine,
        inst: Option<usize>,
    ) -> bool {
        let kind = str_of(n, "type");
        self.notes(n);
        let size = size_of(n);
        let world = world_of(n, parent_world);
        let id = self.session.ids.mint();
        let made = match kind {
            "FRAME" | "COMPONENT" | "COMPONENT_SET" | "INSTANCE" | "SECTION" if self.barred => {
                self.session.count(FRAMES_UNDER_BARS, 1);
                self.links_left_out(n);
                return false;
            }
            "FRAME" | "COMPONENT" | "COMPONENT_SET" | "INSTANCE" | "SECTION" => {
                NodeKind::Artboard {
                    size,
                    corner_radii: radii(n),
                    corner_smoothing: num(n, "cornerSmoothing"),
                }
            }
            "GROUP" => NodeKind::Group,
            "BOOLEAN_OPERATION" => NodeKind::Boolean {
                op: match str_of(n, "booleanOperation") {
                    "SUBTRACT" => BoolOp::Subtract,
                    "INTERSECT" => BoolOp::Intersect,
                    "EXCLUDE" => BoolOp::Exclude,
                    _ => BoolOp::Union,
                },
            },
            "RECTANGLE" => NodeKind::Rect {
                size,
                corner_radii: radii(n),
                corner_smoothing: num(n, "cornerSmoothing"),
            },
            "ELLIPSE" => NodeKind::Ellipse { size, arc: arc(n) },
            "LINE" => NodeKind::Line {
                end: Point::new(size.width, 0.0),
            },
            "VECTOR" | "STAR" | "REGULAR_POLYGON" => {
                let fill = geometry(n, "fillGeometry");
                let outline = geometry(n, "strokeGeometry");
                match (fill, &outline) {
                    // A filled open path: Figma strokes only the drawn segments.
                    (Some(fill), Some(o)) if is_open(&fill, o) => {
                        self.split(n, fill, outline, parent, index, world, parent_world);
                        return true;
                    }
                    (Some(path), _) => NodeKind::Path {
                        path,
                        corner_radii: Vec::new(),
                        corner_smoothing: 0.0,
                        mirror: crate::symmetry::PathMirror::NONE,
                    },
                    // Nothing to fill: drawn from its network when the file
                    // carries one, so its stroke stays a stroke.
                    (None, _) => match (network(n), outline) {
                        (Some(path), _) => NodeKind::Path {
                            path,
                            corner_radii: Vec::new(),
                            corner_smoothing: 0.0,
                            mirror: crate::symmetry::PathMirror::NONE,
                        },
                        // Else its stroke outlined, drawn as a shape.
                        (None, Some(path)) => {
                            self.session.count(
                                Row {
                                    what: "Open paths",
                                    unit: "",
                                    how: "Drawn as their outlined strokes",
                                    part: Part::Layers,
                                },
                                1,
                            );
                            self.outlined(n, path, parent, index, world, parent_world);
                            return true;
                        }
                        (None, None) => {
                            self.session.count(
                                Row {
                                    what: "Shapes without geometry",
                                    unit: "",
                                    how: "Left out",
                                    part: Part::Layers,
                                },
                                1,
                            );
                            self.links_left_out(n);
                            return false;
                        }
                    },
                }
            }
            "TEXT" => self.text(n),
            "SLICE" => NodeKind::Slice { size },
            _ => {
                self.session.count(
                    Row {
                        what: "Layers of a kind Mastik does not have",
                        unit: "",
                        how: "Left out",
                        part: Part::Layers,
                    },
                    1,
                );
                self.links_left_out(n);
                return false;
            }
        };
        self.session.push(Operation::CreateNode {
            id,
            parent,
            index,
            kind: made,
            transform: Some(parent_world.inverse() * world),
            name: Some(str_of(n, "name").to_owned()),
        });
        let fid = str_of(n, "id").to_owned();
        self.nodes.insert(fid.clone(), id);
        self.read_links(id, n);
        self.flags(id, n, kind);
        self.paint(id, n, kind, size);
        if let Some(style) = self.pending_type.take() {
            self.session.push(Operation::SetTypeStyle {
                id,
                style: Some(style),
            });
        }
        match kind {
            "COMPONENT" => {
                self.mains.insert(fid.clone());
            }
            "COMPONENT_SET" => self.session.count(
                Row {
                    what: "Variant sets",
                    unit: "",
                    how: "Each variant came in as its own component",
                    part: Part::Components,
                },
                1,
            ),
            "INSTANCE" => {
                let component = str_of(n, "componentId").to_owned();
                self.shows.insert(fid.clone(), component.clone());
                self.instances.push(Instance {
                    root: id,
                    fid: fid.clone(),
                    component,
                    copies: Vec::new(),
                    nested: inst.is_some() && source_of(&fid).is_some(),
                });
            }
            _ => {}
        }
        // A copy belongs to the innermost instance it sits in, which is this one
        // for its own children.
        let inst = if kind == "INSTANCE" {
            Some(self.instances.len() - 1)
        } else {
            inst
        };
        let mut at = 0;
        let barred = self.barred;
        // `flags` masks only a node that is not a frame.
        self.barred |= kind == "BOOLEAN_OPERATION" || (b_of(n, "isMask") && !is_frame(kind));
        for child in arr(n, "children") {
            if self.node(child, id, at, world, inst) {
                at += 1;
            }
            let cid = str_of(child, "id");
            if let (Some(at), Some(&made)) = (inst, self.nodes.get(cid))
                && source_of(cid).is_some()
            {
                self.instances[at].copies.push((made, cid.to_owned()));
            }
        }
        self.barred = barred;
        true
    }

    /// Node `n`'s prototype links, kept for layer `id` until every layer is made.
    fn read_links(&mut self, id: NodeId, n: &Value) {
        let links = crate::foreign::prototype_in::figma(n, &mut self.session.tally);
        if !links.is_empty() {
            self.links.push((id, links));
        }
    }

    /// The links of node `n`, which the import leaves out, counted.
    fn links_left_out(&mut self, n: &Value) {
        let links = crate::foreign::prototype_in::figma(n, &mut self.session.tally);
        crate::foreign::prototype_in::left_out(links, &mut self.session.tally);
    }

    /// An open path drawn as its outlined stroke, the stroke's paints as fills.
    fn outlined(
        &mut self,
        n: &Value,
        path: BezPath,
        parent: NodeId,
        index: usize,
        world: Affine,
        parent_world: Affine,
    ) {
        let id = self.session.ids.mint();
        self.session.push(Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Path {
                path,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: crate::symmetry::PathMirror::NONE,
            },
            transform: Some(parent_world.inverse() * world),
            name: Some(str_of(n, "name").to_owned()),
        });
        self.nodes.insert(str_of(n, "id").to_owned(), id);
        self.read_links(id, n);
        self.flags(id, n, "VECTOR");
        let size = size_of(n);
        let fills = self.paints(arr(n, "strokes"), size);
        if !fills.is_empty() {
            self.session.push(Operation::SetFills {
                id,
                fills: keyed_by_position(fills),
            });
        }
        let effects = self.effects(n);
        if !effects.is_empty() {
            self.session.push(Operation::SetEffects {
                id,
                effects: keyed_by_position(effects),
            });
        }
    }

    /// A filled open path as a group of two, so no stroke runs along the closing
    /// edge Figma does not draw: its fill from `fillGeometry`, unstroked, and
    /// above it its stroke — the network's centre line, stroked, when the file
    /// carries one, else `outline` filled with the stroke paints.
    #[allow(clippy::too_many_arguments)]
    fn split(
        &mut self,
        n: &Value,
        fill: BezPath,
        outline: Option<BezPath>,
        parent: NodeId,
        index: usize,
        world: Affine,
        parent_world: Affine,
    ) {
        self.session.count(
            Row {
                what: "Filled open paths",
                unit: "",
                how: "Split into a fill and its stroke",
                part: Part::Layers,
            },
            1,
        );
        let size = size_of(n);
        let path = |path| NodeKind::Path {
            path,
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: crate::symmetry::PathMirror::NONE,
        };
        let (id, f, s) = (
            self.session.ids.mint(),
            self.session.ids.mint(),
            self.session.ids.mint(),
        );
        self.session.push(Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Group,
            transform: Some(parent_world.inverse() * world),
            name: Some(str_of(n, "name").to_owned()),
        });
        self.nodes.insert(str_of(n, "id").to_owned(), id);
        self.read_links(id, n);
        self.flags(id, n, "GROUP");
        self.session.push(Operation::CreateNode {
            id: f,
            parent: id,
            index: 0,
            kind: path(fill),
            transform: Some(Affine::IDENTITY),
            name: Some("Fill".to_owned()),
        });
        let only_fill = without(n, &["strokes", "effects"], &["stroke", "effect"]);
        self.paint(f, &only_fill, "VECTOR", size);
        let line = network(n);
        let centred = line.is_some();
        let Some(stroke) = line.or(outline) else {
            return;
        };
        self.session.push(Operation::CreateNode {
            id: s,
            parent: id,
            index: 1,
            kind: path(stroke),
            transform: Some(Affine::IDENTITY),
            name: Some("Stroke".to_owned()),
        });
        if centred {
            let only_stroke = without(
                n,
                &["fills", "fillGeometry", "effects"],
                &["fill", "effect"],
            );
            self.paint(s, &only_stroke, "VECTOR", size);
        } else {
            let fills = self.paints(arr(n, "strokes"), size);
            if !fills.is_empty() {
                self.session.push(Operation::SetFills {
                    id: s,
                    fills: keyed_by_position(fills),
                });
            }
        }
        let only_effects = without(
            n,
            &["fills", "fillGeometry", "strokes"],
            &["fill", "stroke"],
        );
        self.paint(id, &only_effects, "GROUP", size);
        self.parts.insert(id, [f, s]);
    }

    /// Count what a node carries that has no counterpart.
    fn notes(&mut self, n: &Value) {
        if matches!(str_of(n, "layoutMode"), "HORIZONTAL" | "VERTICAL" | "GRID") {
            self.session.count(
                Row {
                    what: "Auto layout",
                    unit: "frames",
                    how: "Kept at their drawn positions",
                    part: Part::Layers,
                },
                1,
            );
        }
        // Once per layer, whether the node or one of its paints is bound.
        let bound = |v: &Value| {
            v.get("boundVariables")
                .and_then(Value::as_object)
                .is_some_and(|m| !m.is_empty())
        };
        if bound(n) || arr(n, "fills").iter().chain(arr(n, "strokes")).any(bound) {
            self.session.count(
                Row {
                    what: "Variables",
                    unit: "layers",
                    how: "Need Figma's Enterprise plan to be read: the values they show were kept",
                    part: Part::Variables,
                },
                1,
            );
        }
    }

    /// Visibility, lock, mask, clipping, opacity, blend and export settings.
    fn flags(&mut self, id: NodeId, n: &Value, kind: &str) {
        if n.get("visible").and_then(Value::as_bool) == Some(false) {
            self.session
                .push(Operation::SetVisible { id, visible: false });
        }
        if b_of(n, "locked") {
            self.session.push(Operation::SetLocked { id, locked: true });
        }
        let frame = is_frame(kind);
        if b_of(n, "isMask") {
            if frame {
                self.session.count(
                    Row {
                        what: "Frames used as masks",
                        unit: "",
                        how: "Left unmasked",
                        part: Part::Layers,
                    },
                    1,
                );
            } else {
                self.session.push(Operation::SetMask { id, mask: true });
                // `VECTOR`, an outline mask, is the default mode.
                let mode = match str_of(n, "maskType") {
                    "ALPHA" => Some(crate::node::MaskMode::Alpha),
                    "LUMINANCE" => Some(crate::node::MaskMode::Luminance),
                    _ => None,
                };
                if let Some(mode) = mode {
                    self.session.push(Operation::SetMaskMode { id, mode });
                }
            }
        }
        if frame {
            self.session.push(Operation::SetClip {
                id,
                clip: kind != "SECTION" && b_of(n, "clipsContent"),
            });
        }
        let opacity = unit_of(n, "opacity");
        if opacity < 1.0 {
            self.session.push(Operation::SetOpacity {
                id,
                opacity: opacity as f32,
            });
        }
        if let Some(blend) = blend_mode(str_of(n, "blendMode")) {
            self.session.push(Operation::SetBlend { id, blend });
        }
        self.exports(id, n);
    }

    /// A node's `exportSettings` as its export settings, the suffix through
    /// `ExportSpec::take_foreign_suffix`: the marker Mastik derives is left for it
    /// to add, and a raster named without one is counted.
    fn exports(&mut self, id: NodeId, n: &Value) {
        let mut exports = Vec::new();
        for e in arr(n, "exportSettings") {
            let format = match str_of(e, "format") {
                "PNG" => ExportFormat::Png,
                "JPG" => ExportFormat::Jpeg,
                "SVG" => ExportFormat::Svg,
                "PDF" => ExportFormat::Pdf,
                _ => {
                    self.session.count(EXPORT_FORMATS, 1);
                    continue;
                }
            };
            let c = e.get("constraint").unwrap_or(&Value::Null);
            let value = num(c, "value");
            let scale = match str_of(c, "type") {
                "WIDTH" if value >= 1.0 => ExportScale::Width(value.round() as u32),
                "HEIGHT" if value >= 1.0 => ExportScale::Height(value.round() as u32),
                _ => ExportScale::times(value).unwrap_or_default(),
            };
            let mut spec = ExportSpec::new(format, scale);
            if spec.take_foreign_suffix(str_of(e, "suffix")) {
                self.session.count(EXPORT_NAMES, 1);
            }
            exports.push(spec);
        }
        self.session.push_exports(id, exports);
    }

    /// Fills, strokes and effects, bound to the node's styles where it still
    /// shows them.
    fn paint(&mut self, id: NodeId, n: &Value, kind: &str, size: Size) {
        // A path drawn from its network has no fill in Figma, whatever it lists.
        let vector = matches!(kind, "VECTOR" | "STAR" | "REGULAR_POLYGON");
        if kind != "LINE" && !(vector && arr(n, "fillGeometry").is_empty()) {
            let fills = self.paints(arr(n, "fills"), size);
            if !fills.is_empty() {
                self.session.push(Operation::SetFills {
                    id,
                    fills: keyed_by_position(fills.clone()),
                });
            }
            if let Some(s) = self.style_for(
                n,
                "fill",
                || StyleValue::Fills(keyed_by_position(fills.clone())),
                |m| matches!(m, Made::Fills(_, v) if *v == fills),
            ) {
                self.session
                    .push(Operation::SetFillStyle { id, style: Some(s) });
            }
            if first_of(n, "fillGeometry").is_some_and(|g| str_of(g, "windingRule") == "EVENODD") {
                self.session.push(Operation::SetFillRule {
                    id,
                    rule: FillRule::EvenOdd,
                });
            }
        }
        let strokes = self.strokes(n, size);
        if !strokes.is_empty() {
            self.session.push(Operation::SetStrokes {
                id,
                strokes: keyed_by_position(strokes.clone()),
            });
        }
        if let Some(s) = self.style_for(
            n,
            "stroke",
            || StyleValue::Strokes(keyed_by_position(strokes.clone())),
            |m| matches!(m, Made::Strokes(_, v) if *v == strokes),
        ) {
            self.session
                .push(Operation::SetStrokeStyle { id, style: Some(s) });
        }
        let effects = self.effects(n);
        if !effects.is_empty() {
            self.session.push(Operation::SetEffects {
                id,
                effects: keyed_by_position(effects.clone()),
            });
        }
        if let Some(s) = self.style_for(
            n,
            "effect",
            || StyleValue::Effects(keyed_by_position(effects.clone())),
            |m| matches!(m, Made::Effects(_, v) if *v == effects),
        ) {
            self.session
                .push(Operation::SetEffectsStyle { id, style: Some(s) });
        }
    }

    /// The style the node names for `slot`: made from this node's values the
    /// first time it is met, and answered for a later user only while `matches`.
    fn style_for(
        &mut self,
        n: &Value,
        slot: &str,
        value: impl FnOnce() -> StyleValue,
        matches: impl Fn(&Made) -> bool,
    ) -> Option<StyleId> {
        let styles = n.get("styles")?;
        let sid = styles
            .get(slot)
            .or_else(|| styles.get(format!("{slot}s")))
            .and_then(Value::as_str)?
            .to_owned();
        if let Some(made) = self.styles.get(&sid) {
            return matches(made).then(|| made_id(made));
        }
        let id = self.session.ids.mint_style();
        let value = value();
        let made = match &value {
            StyleValue::Fills(v) => Made::Fills(id, v.iter().map(|k| k.value.clone()).collect()),
            StyleValue::Strokes(v) => {
                Made::Strokes(id, v.iter().map(|k| k.value.clone()).collect())
            }
            StyleValue::Effects(v) => {
                Made::Effects(id, v.iter().map(|k| k.value.clone()).collect())
            }
            StyleValue::Text(t) => Made::Text(id, t.clone()),
            StyleValue::Layout(_) | StyleValue::Chart(_) => return None,
        };
        let named = self.style_names.get(&sid).unwrap_or(&sid);
        let name = self
            .taken
            .unique(value.slot(), named, "Style", &mut self.session.tally);
        self.session.push(Operation::AddStyle {
            style: Style {
                id,
                name,
                value,
                origin: None,
                forked: None,
                description: String::new(),
            },
        });
        self.styles.insert(sid, made);
        Some(id)
    }

    fn paints(&mut self, paints: &[Value], size: Size) -> Vec<Fill> {
        paints
            .iter()
            .filter_map(|p| {
                Some(Fill {
                    brush: self.brush(p, size)?,
                    visible: p.get("visible").and_then(Value::as_bool) != Some(false),
                })
            })
            .collect()
    }

    /// A paint: a colour, a gradient in the box of `size`, or a picture.
    fn brush(&mut self, p: &Value, size: Size) -> Option<BrushSource> {
        let opacity = unit_of(p, "opacity") as f32;
        let kind = str_of(p, "type");
        match kind {
            "SOLID" => Some(
                crate::Brush::Solid(
                    p.get("color")
                        .map_or(Color::BLACK, colour)
                        .multiply_alpha(opacity),
                )
                .into(),
            ),
            "GRADIENT_LINEAR" | "GRADIENT_RADIAL" | "GRADIENT_ANGULAR" | "GRADIENT_DIAMOND" => {
                if kind == "GRADIENT_DIAMOND" {
                    self.session.count(
                        Row {
                            what: "Diamond gradients",
                            unit: "",
                            how: "Read as radial",
                            part: Part::Layers,
                        },
                        1,
                    );
                }
                Some(gradient(p, kind, size, opacity).into())
            }
            "IMAGE" => {
                let Some(image) = self.picture(str_of(p, "imageRef")) else {
                    self.session.count(
                        Row {
                            what: "Pictures",
                            unit: "",
                            how: "Could not be fetched",
                            part: Part::Pictures,
                        },
                        1,
                    );
                    return None;
                };
                let mut brush = image_brush(image);
                if let crate::Brush::Image(b) = &mut brush {
                    let framed = self.framing(p);
                    (b.image.fit, b.image.crop, b.image.tile_scale) = framed;
                }
                Some(brush.into())
            }
            _ => {
                self.session.count(
                    Row {
                        what: "Video and emoji fills",
                        unit: "",
                        how: "Left out",
                        part: Part::Layers,
                    },
                    1,
                );
                None
            }
        }
    }

    /// How an image paint frames its picture: `FIT` and `FILL` as Mastik's, a
    /// `TILE` at its `scalingFactor`, a `STRETCH` as the crop its
    /// `imageTransform` shows (the node's unit square in the picture's). A
    /// turned or skewed crop, or a turned picture, is drawn unturned, reported.
    fn framing(&mut self, p: &Value) -> (ImageFit, crate::kurbo::Rect, f64) {
        let whole = crate::image::whole_crop();
        if num(p, "rotation") % 360.0 != 0.0 {
            self.session.count(
                Row {
                    what: "Turned pictures",
                    unit: "",
                    how: "Drawn unturned",
                    part: Part::Pictures,
                },
                1,
            );
        }
        match str_of(p, "scaleMode") {
            "FIT" => (ImageFit::Fit, whole, 1.0),
            "TILE" => {
                let s = num(p, "scalingFactor");
                (ImageFit::Tile, whole, if s > 0.0 { s } else { 1.0 })
            }
            "STRETCH" => {
                // Without a transform the whole picture is stretched onto the node.
                let [r0, r1] = arr(p, "imageTransform") else {
                    return (ImageFit::Crop, whole, 1.0);
                };
                let r = |row: &Value, i: usize| row.get(i).and_then(Value::as_f64);
                let [a, b, c, d, e, f] =
                    [r(r0, 0), r(r1, 0), r(r0, 1), r(r1, 1), r(r0, 2), r(r1, 2)]
                        .map(|v| v.unwrap_or(f64::NAN));
                let crop = crate::kurbo::Rect::new(e, f, e + a, f + d);
                if b != 0.0 || c != 0.0 || !(a > 0.0 && d > 0.0) || !crop.is_finite() {
                    self.session.count(
                        Row {
                            what: "Turned or skewed picture crops",
                            unit: "",
                            how: "Shown filling their shape",
                            part: Part::Pictures,
                        },
                        1,
                    );
                    return (ImageFit::Fill, whole, 1.0);
                }
                (ImageFit::Crop, crop, 1.0)
            }
            _ => (ImageFit::Fill, whole, 1.0),
        }
    }

    fn picture(&mut self, reference: &str) -> Option<ImageId> {
        self.session.picture(reference, |archive| {
            archive.entry(&format!("images/{reference}"))
        })
    }

    /// The marker an arrow or marker `strokeCap` draws. The REST API gives one cap
    /// for a vector's ends, so it marks both; a diamond is drawn as a square.
    fn markers(&mut self, n: &Value) -> Option<crate::marker::Marker> {
        use crate::marker::Marker;
        let marker = match str_of(n, "strokeCap") {
            "LINE_ARROW" => Marker::OpenArrow,
            "TRIANGLE_ARROW" | "TRIANGLE_FILLED" => Marker::Arrow,
            "CIRCLE_FILLED" => Marker::Circle,
            "DIAMOND_FILLED" => {
                self.session.count(
                    Row {
                        what: "Diamond line ends",
                        unit: "layers",
                        how: "Drawn as squares",
                        part: Part::Layers,
                    },
                    1,
                );
                Marker::Square
            }
            _ => return None,
        };
        // The file says one cap, not which end wears it.
        self.session.count(
            Row {
                what: "Arrow caps",
                unit: "layers",
                how: "Put on both ends",
                part: Part::Layers,
            },
            1,
        );
        Some(marker)
    }

    fn strokes(&mut self, n: &Value, size: Size) -> Vec<Stroke> {
        // No stroke, nothing to count: `split` reads one node's parts up to
        // three times, and only a centred stroke part keeps its strokes.
        if arr(n, "strokes").is_empty() {
            return Vec::new();
        }
        let width = n.get("strokeWeight").and_then(Value::as_f64).unwrap_or(1.0);
        if n.get("individualStrokeWeights")
            .is_some_and(Value::is_object)
        {
            self.session.count(
                Row {
                    what: "Per-side stroke weights",
                    unit: "",
                    how: "Drawn at the stroke's weight on every side",
                    part: Part::Layers,
                },
                1,
            );
        }
        let cap = match str_of(n, "strokeCap") {
            "ROUND" => crate::kurbo::Cap::Round,
            "SQUARE" => crate::kurbo::Cap::Square,
            // Markers (`markers`), drawn beside a plain end.
            "" | "NONE" | "LINE_ARROW" | "TRIANGLE_ARROW" | "TRIANGLE_FILLED" | "CIRCLE_FILLED"
            | "DIAMOND_FILLED" => crate::kurbo::Cap::Butt,
            _ => {
                self.session.count(
                    Row {
                        what: "Washi tape caps",
                        unit: "strokes",
                        how: "Drawn without them",
                        part: Part::Layers,
                    },
                    1,
                );
                crate::kurbo::Cap::Butt
            }
        };
        let join = match str_of(n, "strokeJoin") {
            "ROUND" => crate::kurbo::Join::Round,
            "BEVEL" => crate::kurbo::Join::Bevel,
            _ => crate::kurbo::Join::Miter,
        };
        let miter = n
            .get("strokeMiterAngle")
            .and_then(Value::as_f64)
            .map_or(4.0, crate::node::miter_ratio_of_degrees);
        let dashes: Vec<f64> = arr(n, "strokeDashes")
            .iter()
            .filter_map(Value::as_f64)
            .collect();
        let align = match str_of(n, "strokeAlign") {
            "INSIDE" => StrokeAlign::Inside,
            "OUTSIDE" => StrokeAlign::Outside,
            _ => StrokeAlign::Center,
        };
        let marker = self.markers(n).unwrap_or_default();
        arr(n, "strokes")
            .to_vec()
            .iter()
            .filter_map(|p| {
                Some(Stroke {
                    brush: self.brush(p, size)?,
                    width,
                    width_var: None,
                    join,
                    cap,
                    end_cap: None,
                    dashes: dashes.clone(),
                    dash_offset: 0.0,
                    miter_limit: miter,
                    dash_fit: false,
                    align,
                    sides: crate::StrokeSides::All,
                    start: marker,
                    end: marker,
                    marker_size: 1.0,
                    profile: None,
                    trim: crate::node::Trim::FULL,
                    visible: p.get("visible").and_then(Value::as_bool) != Some(false),
                })
            })
            .collect()
    }

    fn effects(&mut self, n: &Value) -> Vec<Effect> {
        let mut out = Vec::new();
        for e in arr(n, "effects") {
            let visible = e.get("visible").and_then(Value::as_bool) != Some(false);
            let shadow = || Shadow {
                offset: e
                    .get("offset")
                    .map_or(Vec2::ZERO, |o| Vec2::new(num(o, "x"), num(o, "y"))),
                blur: num(e, "radius"),
                spread: num(e, "spread"),
                color: e.get("color").map_or(Color::BLACK, colour),
                blend: BlendMode::Normal,
            };
            // A progressive blur runs from `startRadius` at `startOffset` to
            // `radius` at `endOffset`, both offsets on the normalised box, as the
            // ramp's own ends are; Figma's runs linearly.
            let blur_of = |e: &Value| match str_of(e, "blurType") {
                "PROGRESSIVE" => {
                    let at = |k: &str| e.get(k).map(|o| Point::new(num(o, "x"), num(o, "y")));
                    let ramp = crate::effect::BlurRamp {
                        end: num(e, "radius"),
                        from: at("startOffset").unwrap_or(Point::new(0.5, 0.0)),
                        to: at("endOffset").unwrap_or(Point::new(0.5, 1.0)),
                        ease: crate::effect::RampEase::Linear,
                    };
                    (num(e, "startRadius"), Some(ramp))
                }
                _ => (num(e, "radius"), None),
            };
            let kind = match str_of(e, "type") {
                "DROP_SHADOW" => EffectKind::DropShadow(shadow()),
                "INNER_SHADOW" => EffectKind::InnerShadow(shadow()),
                "LAYER_BLUR" => {
                    let (radius, ramp) = blur_of(e);
                    EffectKind::LayerBlur { radius, ramp }
                }
                "BACKGROUND_BLUR" => {
                    let (radius, ramp) = blur_of(e);
                    EffectKind::BackgroundBlur { radius, ramp }
                }
                // Figma's grain size and how far it moves the edge; its own
                // noise has no seed or octaves to carry.
                "TEXTURE" => {
                    let size = num(e, "noiseSize");
                    let d = crate::noise::Texture::default();
                    EffectKind::Texture(
                        crate::noise::Texture {
                            size: if size > 0.0 { [size; 2] } else { d.size },
                            amount: num(e, "radius"),
                            ..d
                        }
                        .clamped(),
                    )
                }
                // Figma's glass: its frost is a blur radius and its light a
                // highlight's strength, so the veil stays clear and the rim is
                // white at that strength; a field left out keeps the default.
                "GLASS" => {
                    let or = |k: &str, d: f64| e.get(k).and_then(Value::as_f64).unwrap_or(d);
                    let d = crate::effect::Glass::default();
                    EffectKind::Glass(
                        crate::effect::Glass {
                            blur: or("radius", d.blur),
                            frost: 0.0,
                            bend: or("refraction", d.bend),
                            depth: or("depth", d.depth),
                            dispersion: or("dispersion", d.dispersion),
                            rim: crate::effect::Rim {
                                angle: or("lightAngle", d.rim.angle),
                                width: d.rim.width,
                                color: Color::WHITE.with_alpha(or(
                                    "lightIntensity",
                                    f64::from(d.rim.color.components[3]),
                                )
                                    as f32),
                            },
                        }
                        .clamped(),
                    )
                }
                _ => {
                    self.session.count(
                        Row {
                            what: "Effects Mastik does not have",
                            unit: "",
                            how: "Left out",
                            part: Part::Layers,
                        },
                        1,
                    );
                    continue;
                }
            };
            out.push(Effect {
                visible,
                ..Effect::new(kind)
            });
        }
        out
    }

    /// A text node: its characters, its style as the default and each run of
    /// overrides as spans.
    fn text(&mut self, n: &Value) -> NodeKind {
        let content = str_of(n, "characters").to_owned();
        let base = n.get("style").cloned().unwrap_or(Value::Null);
        let default = type_style(&base, &TextStyle::default(), &self.optical);
        let ink = text_ink(arr(n, "fills"));
        let overrides: Vec<i64> = arr(n, "characterStyleOverrides")
            .iter()
            .filter_map(Value::as_i64)
            .collect();
        let table = n.get("styleOverrideTable");
        let bytes = utf16_to_bytes(&content);
        let mut spans = CharSpans::default();
        let mut runs = vec![(0usize, content.encode_utf16().count(), 0i64)];
        if !overrides.is_empty() {
            runs.clear();
            let mut start = 0;
            for i in 1..=overrides.len() {
                if i == overrides.len() || overrides[i] != overrides[start] {
                    runs.push((start, i, overrides[start]));
                    start = i;
                }
            }
        }
        for (start, end, key) in runs {
            let over = table.and_then(|t| t.get(key.to_string()));
            let style = over.map_or_else(
                || default.clone(),
                |o| type_style(o, &default, &self.optical),
            );
            *self
                .session
                .families
                .entry(style.font_family.clone())
                .or_default() += 1;
            let range = bytes(start)..bytes(end);
            for attr in [
                CharAttr::Family(style.font_family.clone()),
                CharAttr::Size(style.font_size),
                CharAttr::Weight(style.weight),
                CharAttr::Italic(style.italic),
                CharAttr::LetterSpacing(style.letter_spacing),
                CharAttr::LineHeight(style.line_height),
                CharAttr::Underline(style.underline),
                CharAttr::Strikethrough(style.strikethrough),
                CharAttr::Case(style.case),
                CharAttr::Variations(style.variations.clone()),
            ] {
                spans.set(range.clone(), attr, &default);
            }
            // A run whose fills are all hidden draws nothing, as Figma draws it.
            let run_ink = over
                .and_then(|o| {
                    let fills = arr(o, "fills");
                    let hidden =
                        |f: &Value| f.get("visible").and_then(Value::as_bool) == Some(false);
                    if !fills.is_empty() && fills.iter().all(hidden) {
                        Some(Color::new([0.0; 4]))
                    } else {
                        text_ink(fills)
                    }
                })
                .filter(|c| Some(*c) != ink);
            spans.set(range, CharAttr::Color(run_ink), &default);
        }
        let size = size_of(n);
        let typed = crate::style::type_part(&default);
        if let Some(s) = self.style_for(
            n,
            "text",
            || StyleValue::Text(Box::new(typed.clone())),
            |m| matches!(m, Made::Text(_, t) if **t == typed),
        ) {
            self.pending_type = Some(s);
        }
        NodeKind::Text {
            content,
            style: Box::new(default),
            spans,
            para_spans: ParaSpans::default(),
            paragraph: ParagraphStyle {
                align: match str_of(&base, "textAlignHorizontal") {
                    "CENTER" => TextAlign::Center,
                    "RIGHT" => TextAlign::End,
                    "JUSTIFIED" => TextAlign::Justify,
                    _ => TextAlign::Start,
                },
                ..ParagraphStyle::default()
            },
            block: BlockStyle {
                vertical_align: match str_of(&base, "textAlignVertical") {
                    "CENTER" => VerticalAlign::Middle,
                    "BOTTOM" => VerticalAlign::Bottom,
                    _ => VerticalAlign::Top,
                },
                ..BlockStyle::default()
            },
            sizing: match str_of(&base, "textAutoResize") {
                "WIDTH_AND_HEIGHT" => TextSizing::Auto,
                "HEIGHT" => TextSizing::AutoHeight(size.width),
                _ => TextSizing::Fixed(size),
            },
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        }
    }

    /// Whether `inst` is a swap, its main when that is in the file, and each of
    /// its nodes paired with the node it copies, when every one finds it. A
    /// filled open path split on one side and not the other (a fill overridden
    /// off in the copy) is left out, a plain layer of the instance: a group
    /// linked to a path would take the path's edits, and the reverse its children.
    #[allow(clippy::type_complexity)]
    fn matched(&self, inst: &Instance) -> (bool, Option<NodeId>, Option<Vec<(NodeId, NodeId)>>) {
        let main = self
            .nodes
            .get(&inst.component)
            .filter(|_| self.mains.contains(&inst.component))
            .copied();
        // A nested instance showing another component than the copy it sits in
        // is a swap: it keeps that copy's slot, and its nodes copy its own
        // component's, named from its root.
        let swapped = inst.nested
            && source_of(&inst.fid)
                .and_then(|s| self.shows.get(&s))
                .is_some_and(|c| *c != inst.component);
        let copies: Option<Vec<Option<(NodeId, NodeId)>>> = inst
            .copies
            .iter()
            .map(|(id, fid)| {
                let source = if swapped {
                    source_within(fid, &inst.fid)
                } else {
                    source_of(fid)
                };
                let &s = self.nodes.get(&source?)?;
                let split = |n: &NodeId| self.parts.contains_key(n);
                Some((split(id) == split(&s)).then_some((*id, s)))
            })
            .collect();
        (
            swapped,
            main,
            copies.map(|c| c.into_iter().flatten().collect()),
        )
    }

    /// Components become mains; each instance whose every node finds the node it
    /// copies is linked to it, node by node, in one transaction.
    fn components(&mut self) -> Result<(), FigmaError> {
        let mut ops: Vec<Operation> = self
            .mains
            .iter()
            .filter_map(|m| self.nodes.get(m))
            .map(|&id| Operation::SetComponent {
                id,
                component: true,
            })
            .collect();
        let (mut linked, mut missing, mut unmatched) = (0, 0, 0);
        let matched: Vec<_> = self.instances.iter().map(|i| self.matched(i)).collect();
        // A swapped nested instance that cannot be swapped here (its component
        // is a team library's, absent from the file) is no copy of the slot it
        // sits in: linked there, it would take the original's children.
        let unswapped: FxHashSet<NodeId> = self
            .instances
            .iter()
            .zip(&matched)
            .filter(|(_, (swapped, main, copies))| *swapped && (main.is_none() || copies.is_none()))
            .map(|(inst, _)| inst.root)
            .collect();
        for (inst, (swapped, main, copies)) in self.instances.iter().zip(matched) {
            let copies = copies.map(|c| {
                c.into_iter()
                    .filter(|(id, _)| !unswapped.contains(id))
                    .collect::<Vec<_>>()
            });
            match (main, copies) {
                (Some(main), Some(copies)) => {
                    linked += 1;
                    if !inst.nested {
                        ops.push(Operation::SetLink {
                            id: inst.root,
                            link: Some(main),
                        });
                    } else if swapped {
                        ops.push(Operation::SetSwap {
                            id: inst.root,
                            swap: Some(main),
                        });
                    }
                    // A split open path's parts are linked part to part.
                    let parts = copies.iter().filter_map(|(id, s)| {
                        Some(self.parts.get(id)?.iter().zip(self.parts.get(s)?.iter()))
                    });
                    let parts: Vec<(NodeId, NodeId)> =
                        parts.flatten().map(|(a, b)| (*a, *b)).collect();
                    ops.extend(
                        copies
                            .into_iter()
                            .chain(parts)
                            .map(|(id, s)| Operation::SetLink { id, link: Some(s) }),
                    );
                }
                (None, _) => missing += 1,
                (Some(_), None) => unmatched += 1,
            }
        }
        if missing > 0 {
            self.session.count(MAIN_MISSING, missing);
        }
        if unmatched > 0 {
            self.session.count(
                Row {
                    what: "Instances whose layers are not their main's",
                    unit: "",
                    how: "Kept as plain layers",
                    part: Part::Components,
                },
                unmatched,
            );
        }
        // Linked as a whole or not at all: a rule the commit refuses is instances
        // kept plain, not a failed import.
        if self.session.commit(ops.clone()).is_err() {
            let mains: Vec<Operation> = ops
                .into_iter()
                .filter(|op| matches!(op, Operation::SetComponent { .. }))
                .collect();
            self.session.commit(mains)?;
            self.session.count(MAIN_UNMATCHED, linked);
        }
        Ok(())
    }
}

fn made_id(m: &Made) -> StyleId {
    match m {
        Made::Fills(id, _) | Made::Strokes(id, _) | Made::Effects(id, _) | Made::Text(id, _) => *id,
    }
}

/// The node an instance's copy `I<instance>;<rest>` copies: `rest`, itself
/// prefixed with `I` when it names a copy inside a nested instance.
fn source_of(id: &str) -> Option<String> {
    let rest = id.strip_prefix('I')?.split_once(';')?.1;
    Some(if rest.contains(';') {
        format!("I{rest}")
    } else {
        rest.to_owned()
    })
}

/// `n` with the paint lists `keys` emptied and the styles naming `slots` (each
/// either singular or plural) taken off, so `Builder::paint` writes the rest.
fn without(n: &Value, keys: &[&str], slots: &[&str]) -> Value {
    let mut out = n.clone();
    for k in keys {
        out[*k] = Value::Array(Vec::new());
    }
    if let Some(styles) = out.get_mut("styles").and_then(Value::as_object_mut) {
        for s in slots {
            styles.remove(*s);
            styles.remove(&format!("{s}s"));
        }
    }
    out
}

/// Whether a filled path is drawn open: a closed outline strokes into two
/// contours (either side of the line), an open one into one, so its stroke
/// has fewer than twice the fill's. A dashed open path splits into many and
/// reads as closed; a closed path whose stroke swallows its inside reads as
/// open, which draws the same.
fn is_open(fill: &BezPath, outline: &BezPath) -> bool {
    let contours = |p: &BezPath| {
        p.elements()
            .iter()
            .filter(|e| matches!(e, crate::kurbo::PathEl::MoveTo(_)))
            .count()
    };
    contours(outline) < 2 * contours(fill)
}

/// The node a copy `<root>;<rest>` inside the swapped instance `root` copies in
/// the component that instance shows: `rest`, prefixed with `I` when it names a
/// copy inside a nested instance there.
fn source_within(id: &str, root: &str) -> Option<String> {
    let rest = id.strip_prefix(root)?.strip_prefix(';')?;
    Some(if rest.contains(';') {
        format!("I{rest}")
    } else {
        rest.to_owned()
    })
}

/// The first element of `n`'s array `k`.
fn first_of<'a>(n: &'a Value, k: &str) -> Option<&'a Value> {
    arr(n, k).first()
}

/// A node's own size, its bounding box's where it has none.
fn size_of(n: &Value) -> Size {
    if let Some(s) = n.get("size") {
        return Size::new(num(s, "x").max(0.0), num(s, "y").max(0.0));
    }
    n.get("absoluteBoundingBox").map_or(Size::ZERO, |b| {
        Size::new(num(b, "width").max(0.0), num(b, "height").max(0.0))
    })
}

/// Where a node sits on the page: its `relativeTransform` in `parent_world`,
/// else its bounding box's corner, which is already on the page.
fn world_of(n: &Value, parent_world: Affine) -> Affine {
    let rows = arr(n, "relativeTransform");
    if let [r0, r1] = rows {
        let r = |row: &Value, i: usize| row.get(i).and_then(Value::as_f64).unwrap_or(0.0);
        let world = parent_world
            * Affine::new([r(r0, 0), r(r1, 0), r(r0, 1), r(r1, 1), r(r0, 2), r(r1, 2)]);
        // A singular or overflowing placement makes every child's local one
        // (`parent_world.inverse() * world`) non-finite, failing the whole read:
        // the box's corner stands in, as for a node with none.
        if world.is_finite() && world.inverse().is_finite() {
            return world;
        }
    }
    n.get("absoluteBoundingBox").map_or(Affine::IDENTITY, |b| {
        Affine::translate((num(b, "x"), num(b, "y")))
    })
}

fn radii(n: &Value) -> RoundedRectRadii {
    if let [a, b, c, d] = arr(n, "rectangleCornerRadii") {
        let v = |x: &Value| x.as_f64().unwrap_or(0.0).max(0.0);
        return RoundedRectRadii::new(v(a), v(b), v(c), v(d));
    }
    RoundedRectRadii::from_single_radius(num(n, "cornerRadius").max(0.0))
}

/// An ellipse's `arcData` as its arc: a full turn (stored as an `f32` 2π, a
/// hair past 360°) is the whole ellipse, a ring when it has an inner radius; an
/// arc running backwards is the same arc read from its end.
fn arc(n: &Value) -> EllipseArc {
    let Some(a) = n.get("arcData") else {
        return EllipseArc::default();
    };
    // Held far past any turn before `to_degrees`, which a huge angle overflows.
    let angle = |k: &str| num(a, k).clamp(-1e6, 1e6);
    let (start, end) = (angle("startingAngle"), angle("endingAngle"));
    let ratio = num(a, "innerRadius").clamp(0.0, 0.99);
    let (from, sweep) = if end < start {
        (end, (start - end).to_degrees())
    } else {
        (start, (end - start).to_degrees())
    };
    if sweep >= 359.999 && ratio == 0.0 {
        return EllipseArc::default();
    }
    EllipseArc {
        start: from.to_degrees().rem_euclid(360.0),
        sweep: if sweep >= 359.999 || sweep == 0.0 {
            360.0
        } else {
            sweep
        },
        ratio,
    }
}

/// A node's outline from its `fillGeometry` or `strokeGeometry`, every path of
/// it, in the node's own space.
fn geometry(n: &Value, key: &str) -> Option<BezPath> {
    let mut out = BezPath::new();
    for g in arr(n, key) {
        if let Ok(p) = BezPath::from_svg(str_of(g, "path")) {
            out.extend(p);
        }
    }
    (!out.elements().is_empty()).then_some(out)
}

/// A node's centre line from its `vectorNetwork`, in the node's own space: each
/// segment a cubic from its tangents (relative to its ends) or a line when both
/// are zero, chained end to start, and a chain that comes back closed.
fn network(n: &Value) -> Option<BezPath> {
    let vn = n.get("vectorNetwork")?;
    let at: Vec<Point> = arr(vn, "vertices")
        .iter()
        .map(|v| {
            let p = v.get("position").unwrap_or(&Value::Null);
            Point::new(num(p, "x"), num(p, "y"))
        })
        .collect();
    let tangent = |s: &Value, key: &str| {
        let t = s.get(key).unwrap_or(&Value::Null);
        Vec2::new(num(t, "x"), num(t, "y"))
    };
    let segs: Vec<(usize, Vec2, Vec2, usize)> = arr(vn, "segments")
        .iter()
        .filter_map(|s| {
            let end = |key| s.get(key).and_then(Value::as_u64).map(|i| i as usize);
            let (a, b) = (end("start")?, end("end")?);
            (a < at.len() && b < at.len())
                .then(|| (a, tangent(s, "startTangent"), tangent(s, "endTangent"), b))
        })
        .collect();
    let mut leaving: Vec<Vec<usize>> = vec![Vec::new(); at.len()];
    let mut arriving = vec![0usize; at.len()];
    for (i, s) in segs.iter().enumerate() {
        leaving[s.0].push(i);
        arriving[s.3] += 1;
    }
    let mut used = vec![false; segs.len()];
    let mut out = BezPath::new();
    // Chains start where nothing leads in first, so a run is not split; loops
    // are what is left.
    let order = (0..segs.len()).filter(|&i| arriving[segs[i].0] == 0);
    let order: Vec<usize> = order.chain(0..segs.len()).collect();
    for first in order {
        if used[first] {
            continue;
        }
        let origin = segs[first].0;
        out.move_to(at[origin]);
        let mut next = Some(first);
        let mut end = origin;
        while let Some(i) = next {
            used[i] = true;
            let (a, t0, t1, b) = segs[i];
            if t0 == Vec2::ZERO && t1 == Vec2::ZERO {
                out.line_to(at[b]);
            } else {
                out.curve_to(at[a] + t0, at[b] + t1, at[b]);
            }
            end = b;
            next = leaving[b].iter().copied().find(|&j| !used[j]);
        }
        if end == origin {
            out.close_path();
        }
    }
    (!out.elements().is_empty()).then_some(out)
}

/// A gradient paint in a box of `size`: Figma's handles are fractions of it — the
/// start, the end, and the far edge of the ellipse's other axis.
fn gradient(p: &Value, kind: &str, size: Size, alpha: f32) -> crate::Brush {
    let handle = |i: usize| {
        arr(p, "gradientHandlePositions")
            .get(i)
            .map_or(Point::ZERO, |h| {
                Point::new(num(h, "x") * size.width, num(h, "y") * size.height)
            })
    };
    let stops: Vec<peniko::ColorStop> = arr(p, "gradientStops")
        .iter()
        .map(|s| peniko::ColorStop {
            offset: num(s, "position").clamp(0.0, 1.0) as f32,
            color: peniko::color::DynamicColor::from_alpha_color(
                s.get("color").map_or(Color::BLACK, colour),
            ),
        })
        .collect();
    let (p0, p1, p2) = (handle(0), handle(1), handle(2));
    let (gradient, transform) = match kind {
        "GRADIENT_LINEAR" => (
            peniko::Gradient::new_linear((p0.x, p0.y), (p1.x, p1.y)),
            Affine::IDENTITY,
        ),
        _ => {
            // The unit circle mapped onto the handles' ellipse.
            let (u, v) = (p1 - p0, p2 - p0);
            let onto = Affine::new([u.x, u.y, v.x, v.y, p0.x, p0.y]);
            let unit = if kind == "GRADIENT_ANGULAR" {
                peniko::Gradient::new_sweep((0.0, 0.0), 0.0, std::f32::consts::TAU)
            } else {
                peniko::Gradient::new_radial((0.0, 0.0), 1.0)
            };
            (unit, onto)
        }
    };
    // A file's ramp with no stop is read as it is drawn, not refused.
    crate::Brush::Gradient(GradientBrush {
        gradient: gradient.with_stops(stops.as_slice()),
        transform,
        opacity: alpha,
    })
    .repaired_gradient()
}

/// The colour a text or a run of it is drawn in: its first visible solid
/// fill's, at the fill's opacity.
fn text_ink(fills: &[Value]) -> Option<Color> {
    let f = fills
        .iter()
        .find(|f| f.get("visible").and_then(Value::as_bool) != Some(false))?;
    (str_of(f, "type") == "SOLID").then(|| {
        f.get("color")
            .map_or(Color::BLACK, colour)
            .multiply_alpha(unit_of(f, "opacity") as f32)
    })
}

/// The opacity-like number `k` of `v`, 1 when absent, held to `0..=1`: a wild
/// value would otherwise reach an operation that refuses the whole import.
fn unit_of(v: &Value, k: &str) -> f64 {
    v.get(k)
        .and_then(Value::as_f64)
        .unwrap_or(1.0)
        .clamp(0.0, 1.0)
}

/// A Figma colour, channels in `0..=1`.
fn colour(c: &Value) -> Color {
    let ch = |k: &str| num(c, k).clamp(0.0, 1.0) as f32;
    Color::new([
        ch("r"),
        ch("g"),
        ch("b"),
        c.get("a")
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0) as f32,
    ])
}

/// A Figma type style laid over `base`: what it states replaces what `base` has,
/// its optical size pinned ([`pinned_optical_size`]).
fn type_style(s: &Value, base: &TextStyle, optical: &OpticalSizes) -> TextStyle {
    let f = |k: &str| s.get(k).and_then(Value::as_f64);
    let line_height = match str_of(s, "lineHeightUnit") {
        "PIXELS" => f("lineHeightPx").map(|h| Some(Length::Px(h))),
        "FONT_SIZE_%" => f("lineHeightPercentFontSize").map(|p| Some(Length::Em(p / 100.0))),
        "INTRINSIC_%" => Some(None),
        _ => None,
    };
    let decoration = str_of(s, "textDecoration");
    let style = TextStyle {
        font_family: s
            .get("fontFamily")
            .and_then(Value::as_str)
            .map_or_else(|| base.font_family.clone(), str::to_owned),
        font_size: f("fontSize").unwrap_or(base.font_size),
        weight: f("fontWeight").map_or(base.weight, |w| w as u16),
        italic: s
            .get("italic")
            .and_then(Value::as_bool)
            .unwrap_or(base.italic),
        letter_spacing: f("letterSpacing").map_or(base.letter_spacing, Length::Px),
        line_height: line_height.unwrap_or(base.line_height),
        underline: if decoration.is_empty() {
            base.underline
        } else {
            (decoration == "UNDERLINE").then(Decoration::default)
        },
        strikethrough: if decoration.is_empty() {
            base.strikethrough
        } else {
            (decoration == "STRIKETHROUGH").then(Decoration::default)
        },
        case: match str_of(s, "textCase") {
            "UPPER" => TextCase::Upper,
            "LOWER" => TextCase::Lower,
            "TITLE" => TextCase::Title,
            "ORIGINAL" => TextCase::Original,
            _ => base.case,
        },
        ..base.clone()
    };
    crate::foreign::canonical_style(pinned_optical_size(style, optical))
}

/// The default optical size of families this thread may hold no face of, by their
/// lowercased name: what [`OPTICAL_SIZES`] holds.
type OpticalSizes = std::collections::HashMap<String, f64>;

/// `style` with `opsz` stored at its face's default. Figma draws a variable face
/// at its default instance whatever the size, where a style storing no `opsz`
/// tracks the size as CSS's `font-optical-sizing: auto` does, which sets Inter
/// several percent narrower from 20 px up. A family neither core nor `optical`
/// knows keeps auto.
fn pinned_optical_size(mut style: TextStyle, optical: &OpticalSizes) -> TextStyle {
    style.variations.retain(|a| a.tag != crate::OPSZ);
    let default = crate::text::family_axes(&style.font_family)
        .into_iter()
        .find(|a| a.tag == crate::OPSZ)
        .map(|a| a.default)
        .or_else(|| optical.get(&style.font_family.to_lowercase()).copied());
    if let Some(default) = default.filter(|d| d.is_finite()) {
        style
            .variations
            .push(crate::AxisSetting::new(crate::OPSZ, default));
    }
    style
}

/// A blend mode other than the default, or `None` for the default.
fn blend_mode(s: &str) -> Option<BlendMode> {
    Some(match s {
        "DARKEN" => BlendMode::Darken,
        "MULTIPLY" => BlendMode::Multiply,
        "COLOR_BURN" | "LINEAR_BURN" => BlendMode::ColorBurn,
        "LIGHTEN" => BlendMode::Lighten,
        "SCREEN" => BlendMode::Screen,
        "COLOR_DODGE" | "LINEAR_DODGE" => BlendMode::ColorDodge,
        "OVERLAY" => BlendMode::Overlay,
        "SOFT_LIGHT" => BlendMode::SoftLight,
        "HARD_LIGHT" => BlendMode::HardLight,
        "DIFFERENCE" => BlendMode::Difference,
        "EXCLUSION" => BlendMode::Exclusion,
        "HUE" => BlendMode::Hue,
        "SATURATION" => BlendMode::Saturation,
        "COLOR" => BlendMode::Color,
        "LUMINOSITY" => BlendMode::Luminosity,
        _ => return None,
    })
}
