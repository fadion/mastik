//! Penpot import: a `.penpot` export read into a new document — its pages,
//! boards, shapes, components, library colours and typographies as Mastik's own.
//!
//! A `.penpot` file (Penpot 2's export, its third format) is a zip of JSON: a
//! `manifest.json` naming the files inside it, then per file `files/<file>.json`,
//! `files/<file>/pages/<page>.json`, one `files/<file>/pages/<page>/<shape>.json`
//! per shape, and `colors/`, `typographies/`, `components/` and `media/` beside
//! them; pictures sit under `objects/`. The older binary export is unpacked into
//! those same entries first (`crate::penpot_v1`).
//!
//! Penpot places every shape in page space: a box (`x`, `y`, `width`, `height`)
//! turned by `transform` about its centre, a path by its own absolute outline.
//! Each node here is placed in its parent's space by dividing out the parent's.
//!
//! An instance's shapes each name the main shape they copy (`shapeRef`), which
//! is Mastik's link; an instance whose every copy finds its main is linked whole,
//! any other is kept as plain layers and reported.
//!
//! An archive exported with its libraries holds those files too: the file that
//! is no other's library is read, and its libraries' pages come after its own so
//! their mains are in the document.

use crate::document::Document;
use crate::effect::{Effect, EffectKind, Shadow};
use crate::export::{ExportFormat, ExportScale, ExportSpec};
pub use crate::foreign::Read;
use crate::foreign::{
    Archive, EXPORT_FORMATS, EXPORT_NAMES, FRAMES_UNDER_BARS, MAIN_MISSING, MAIN_UNMATCHED, Names,
    PICTURES_UNREAD, Part, Row, Session, UNKNOWN_LAYERS, arr, b_of, either_str, num, str_of,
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
use crate::variable::{BrushSource, Cell, Mode, VarId, VarKind, Variable};
use crate::{BlockStyle, TextSizing, VerticalAlign};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value;
use std::collections::BTreeMap;

/// Why a file could not be read at all.
#[derive(Debug, thiserror::Error)]
pub enum PenpotError {
    #[error("not a Penpot export: it has no manifest.json")]
    NoManifest,
    #[error(
        "a binary Penpot export of a version Mastik does not read; open it in Penpot and export it again"
    )]
    OldFormat,
    #[error("not a Penpot export: {0}")]
    Json(String),
    #[error("the file has no pages")]
    NoPages,
    #[error("the document did not build: {0}")]
    Build(#[from] OpError),
}

/// The id Penpot gives every page's root frame.
const ROOT: &str = "00000000-0000-0000-0000-000000000000";

/// How deep shapes may nest before the rest is left out. Shapes link by id, so
/// nothing in the JSON bounds the depth, and each level is a stack frame on the
/// reading worker; Penpot's own files nest a few dozen deep at most.
const MAX_NESTING: usize = 128;

/// Whether `bytes` are Penpot's older binary export rather than a zip; the
/// version `crate::penpot_v1` reads is told apart by `penpot_v1::is_binfile`.
pub fn is_old_format(bytes: &[u8]) -> bool {
    !bytes.starts_with(b"PK\x03\x04")
}

/// Read the Penpot export behind `archive` into a new document, minting from
/// `ids` and handing pictures to `images`.
pub fn read(
    archive: &mut dyn Archive,
    ids: &mut IdSource,
    images: &mut dyn ImageSink,
) -> Result<Read, PenpotError> {
    let manifest = json(archive, "manifest.json")?.ok_or(PenpotError::NoManifest)?;
    let files: Vec<(String, String)> = arr(&manifest, "files")
        .iter()
        .map(|f| (str_of(f, "id").to_owned(), str_of(f, "name").to_owned()))
        .collect();
    let relations: Vec<(String, String)> = arr(&manifest, "relations")
        .iter()
        .filter_map(|r| {
            let r = r.as_array()?;
            Some((
                r.first()?.as_str()?.to_owned(),
                r.get(1)?.as_str()?.to_owned(),
            ))
        })
        .collect();
    let libraries: FxHashSet<&str> = relations.iter().map(|(_, lib)| lib.as_str()).collect();
    let Some((main, name)) = files
        .iter()
        .find(|(id, _)| !libraries.contains(id.as_str()))
        .or(files.first())
        .cloned()
    else {
        return Err(PenpotError::NoPages);
    };
    let mut read: Vec<String> = vec![main.clone()];
    read.extend(
        relations
            .iter()
            .filter(|(file, _)| *file == main)
            .map(|(_, lib)| lib.clone()),
    );
    let names = archive.names();
    let first = ids.mint();
    let mut b = Builder {
        session: Session::new(first, ids, archive, images),
        names,
        shapes: FxHashMap::default(),
        nodes: FxHashMap::default(),
        colours: FxHashMap::default(),
        typographies: FxHashMap::default(),
        taken: Names::default(),
        pages: 0,
        first,
        links: Vec::new(),
        flows: Vec::new(),
        barred: false,
    };
    let left = files.iter().filter(|(id, _)| !read.contains(id)).count();
    if left > 0 {
        b.session.tally.count(
            Row {
                what: "Other files in the export",
                unit: "",
                how: "Left out: one file at a time",
                part: Part::Layers,
            },
            left,
        );
    }
    b.assets(&read)?;
    for (i, file) in read.iter().enumerate() {
        let prefix = (i > 0).then(|| {
            files
                .iter()
                .find(|(id, _)| id == file)
                .map_or_else(String::new, |(_, n)| n.clone())
        });
        b.file(file, prefix.as_deref())?;
    }
    if b.pages == 0 {
        return Err(PenpotError::NoPages);
    }
    // Once every shape is made, so a link to a later board finds it.
    let links = std::mem::take(&mut b.links);
    let reactions = crate::foreign::prototype_in::reaction_ops(
        links,
        &b.nodes,
        b.session.ids,
        &mut b.session.tally,
    );
    b.session.ops.extend(reactions);
    for (page, starts) in std::mem::take(&mut b.flows) {
        if let Some(op) =
            crate::foreign::prototype_in::flow_op(page, &starts, &b.nodes, b.session.ids)
        {
            b.session.ops.push(op);
        }
    }
    let ops = std::mem::take(&mut b.session.ops);
    b.session.commit(ops)?;
    b.components()?;
    Ok(b.session.into_read(name))
}

fn json(archive: &mut dyn Archive, name: &str) -> Result<Option<Value>, PenpotError> {
    archive
        .entry(name)
        .map(|bytes| serde_json::from_slice(&bytes).map_err(|e| PenpotError::Json(e.to_string())))
        .transpose()
}

struct Builder<'a> {
    session: Session<'a>,
    /// Every entry in the archive, for the folders the manifest does not list.
    names: Vec<String>,
    /// Penpot shape id → the shape, for the second pass.
    shapes: FxHashMap<String, Value>,
    /// Penpot shape id → the node made for it.
    nodes: FxHashMap<String, NodeId>,
    /// Library colour id → its variable and the opacity its value carries.
    colours: FxHashMap<String, (VarId, f32)>,
    typographies: FxHashMap<String, (StyleId, TextStyle)>,
    /// Style names given out, by slot; `None` holds the colour variables'.
    taken: Names<Option<StyleSlot>>,
    /// How many pages have been written.
    pages: usize,
    /// The document's own first page, which the first Penpot page becomes.
    first: NodeId,
    /// Each shape's prototype links, made reactions once every shape is made.
    links: Vec<(NodeId, Vec<crate::foreign::prototype_in::Link>)>,
    /// Each page's flows, by name and start shape.
    flows: Vec<(NodeId, Vec<(String, String)>)>,
    /// Whether the shape being read sits under a boolean or a mask, where a
    /// board may not go.
    barred: bool,
}

impl Builder<'_> {
    /// The links of `shape`, which the import leaves out, counted.
    fn links_left_out(&mut self, shape: &Value) {
        let links = crate::foreign::prototype_in::penpot(shape, &mut self.session.tally);
        crate::foreign::prototype_in::left_out(links, &mut self.session.tally);
    }

    /// The entries under `dir/`, sorted.
    fn listed(&self, dir: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .names
            .iter()
            .filter(|n| n.starts_with(dir) && n.ends_with(".json"))
            .filter(|n| !n[dir.len()..].contains('/'))
            .cloned()
            .collect();
        out.sort();
        out
    }

    /// Library colours as colour variables in one mode, typographies as text
    /// styles, from every file read.
    fn assets(&mut self, files: &[String]) -> Result<(), PenpotError> {
        let mut colours = Vec::new();
        let mut types = Vec::new();
        for file in files {
            for name in self.listed(&format!("files/{file}/colors/")) {
                colours.extend(json(self.session.archive, &name)?);
            }
            for name in self.listed(&format!("files/{file}/typographies/")) {
                types.extend(json(self.session.archive, &name)?);
            }
        }
        let solid_colours: Vec<&Value> = colours
            .iter()
            .filter(|c| c.get("color").and_then(Value::as_str).is_some())
            .collect();
        if solid_colours.len() < colours.len() {
            self.session.count(
                Row {
                    what: "Gradient and picture colours",
                    unit: "",
                    how: "Left out",
                    part: Part::Variables,
                },
                colours.len() - solid_colours.len(),
            );
        }
        if !solid_colours.is_empty() {
            let mode = self.session.ids.mint_mode();
            self.session.push(Operation::AddMode {
                collection: crate::variable::CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Default".into(),
                },
                index: 0,
                cells: vec![],
            });
            for c in solid_colours {
                let var = self.session.ids.mint_var();
                let colour = hex(str_of(c, "color"), opacity(c, "opacity"));
                self.colours
                    .insert(str_of(c, "id").to_owned(), (var, opacity(c, "opacity")));
                let name =
                    self.taken
                        .unique(None, &asset_name(c), "Colour", &mut self.session.tally);
                self.session.ops.push(Operation::AddVariable {
                    var: Variable {
                        id: var,
                        name,
                        kind: VarKind::Color,
                        cells: [(mode, Cell::Color(colour))].into(),
                        scope: None,
                        origin: None,
                        forked: None,
                        description: String::new(),
                    },
                });
            }
        }
        for t in &types {
            let ts = crate::style::type_part(&leaf_style(t));
            let id = self.session.ids.mint_style();
            let name = self.taken.unique(
                Some(StyleSlot::Text),
                &asset_name(t),
                "Style",
                &mut self.session.tally,
            );
            self.session.push(Operation::AddStyle {
                style: Style {
                    id,
                    name,
                    value: StyleValue::Text(Box::new(ts.clone())),
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            });
            self.typographies
                .insert(str_of(t, "id").to_owned(), (id, ts));
        }
        Ok(())
    }

    /// One file's pages, in Penpot's order, named after the file when it is a
    /// library brought along.
    fn file(&mut self, file: &str, library: Option<&str>) -> Result<(), PenpotError> {
        let mut pages = Vec::new();
        for name in self.listed(&format!("files/{file}/pages/")) {
            if let Some(page) = json(self.session.archive, &name)? {
                pages.push(page);
            }
        }
        pages.sort_by_key(|p| num(p, "index") as i64);
        if library.is_some() && !pages.is_empty() {
            self.session.count(
                Row {
                    what: "Library pages",
                    unit: "",
                    how: "Brought in after the file's own, for their components",
                    part: Part::Components,
                },
                pages.len(),
            );
        }
        for page in pages {
            let pid = str_of(&page, "id").to_owned();
            let dir = format!("files/{file}/pages/{pid}/");
            for name in self.listed(&dir) {
                if let Some(shape) = json(self.session.archive, &name)? {
                    self.shapes.insert(str_of(&shape, "id").to_owned(), shape);
                }
            }
            // Shape ids are UUIDs, except the root's, which every page shares.
            let root = self.shapes.remove(ROOT);
            let name = match library {
                Some(lib) => format!("{lib} · {}", str_of(&page, "name")),
                None => str_of(&page, "name").to_owned(),
            };
            let id = if self.pages == 0 {
                self.first
            } else {
                self.session.ids.mint()
            };
            if self.pages == 0 {
                self.session.push(Operation::SetName { id, name });
            } else {
                self.session.push(Operation::AddPage {
                    id,
                    index: self.pages,
                    name,
                    ground: None,
                    draft: false,
                    modes: Vec::new(),
                    flows: Vec::new(),
                    play: Default::default(),
                });
            }
            self.pages += 1;
            self.session.tally.page = Some(id);
            self.flows
                .push((id, crate::foreign::prototype_in::penpot_flows(&page)));
            if let Some(root) = root {
                let mut placed = 0;
                for child in &child_ids(&root) {
                    placed += usize::from(self.shape(child, id, placed, Affine::IDENTITY, 1));
                }
            }
        }
        self.session.tally.page = None;
        Ok(())
    }

    /// A board's own flags: whether it clips, and whether an export leaves its
    /// fill out. Kept out of [`Self::shape`], whose stack frame every level of
    /// a deep chain pays for.
    #[inline(never)]
    fn board(&mut self, id: NodeId, shape: &Value) {
        self.session.push(Operation::SetClip {
            id,
            clip: !b_of(shape, "showContent"),
        });
        if b_of(shape, "hideFillOnExport") {
            self.session
                .push(Operation::SetFillHiddenInExport { id, hidden: true });
        }
    }

    /// One shape and what it holds, at `index` under `parent`, whose world
    /// placement is `parent_world`, `depth` levels below the page. False when it
    /// was left out, so the caller's next sibling takes the same index. A shape
    /// already placed (one listed inside itself, or by two parents) is left out.
    fn shape(
        &mut self,
        sid: &str,
        parent: NodeId,
        index: usize,
        parent_world: Affine,
        depth: usize,
    ) -> bool {
        if self.nodes.contains_key(sid) {
            self.session.count(
                Row {
                    what: "Layers listed inside themselves or twice",
                    unit: "",
                    how: "Placed once",
                    part: Part::Layers,
                },
                1,
            );
            return false;
        }
        let Some(shape) = self.shapes.get(sid).cloned() else {
            return false;
        };
        if depth > MAX_NESTING {
            self.session.count(
                Row {
                    what: "Layers nested too deeply",
                    unit: "",
                    how: "Left out",
                    part: Part::Layers,
                },
                1,
            );
            self.links_left_out(&shape);
            return false;
        }
        let kind = str_of(&shape, "type");
        if kind == "frame" && self.barred {
            self.session.count(FRAMES_UNDER_BARS, 1);
            self.links_left_out(&shape);
            return false;
        }
        if matches!(str_of(&shape, "layout"), "flex" | "grid") {
            self.session.count(
                Row {
                    what: "Flex and grid layout",
                    unit: "boards",
                    how: "Kept at their drawn positions",
                    part: Part::Layers,
                },
                1,
            );
        }
        let id = self.session.ids.mint();
        let size = box_size(&shape);
        let mut ink = None;
        let (node_kind, world) = match kind {
            "frame" => (
                NodeKind::Artboard {
                    size,
                    corner_radii: radii(&shape),
                    corner_smoothing: 0.0,
                },
                box_world(&shape),
            ),
            "rect" => (
                NodeKind::Rect {
                    size,
                    corner_radii: radii(&shape),
                    corner_smoothing: 0.0,
                },
                box_world(&shape),
            ),
            "circle" => (
                NodeKind::Ellipse {
                    size,
                    arc: EllipseArc::default(),
                },
                box_world(&shape),
            ),
            "image" => (
                NodeKind::Rect {
                    size,
                    corner_radii: radii(&shape),
                    corner_smoothing: 0.0,
                },
                box_world(&shape),
            ),
            "text" => {
                let (k, colour) = self.text_kind(&shape);
                ink = Some(colour);
                (k, box_world(&shape))
            }
            "group" => (NodeKind::Group, corner_world(&shape)),
            "bool" => (
                NodeKind::Boolean {
                    op: match str_of(&shape, "boolType") {
                        "difference" => BoolOp::Subtract,
                        "intersection" => BoolOp::Intersect,
                        "exclude" => BoolOp::Exclude,
                        _ => BoolOp::Union,
                    },
                },
                corner_world(&shape),
            ),
            "path" => {
                let world = corner_world(&shape);
                let Some(path) = path_of(&shape, world) else {
                    self.session.count(
                        Row {
                            what: "Paths that could not be read",
                            unit: "",
                            how: "Left out",
                            part: Part::Layers,
                        },
                        1,
                    );
                    self.links_left_out(&shape);
                    return false;
                };
                (
                    NodeKind::Path {
                        path,
                        corner_radii: Vec::new(),
                        corner_smoothing: 0.0,
                        mirror: crate::symmetry::PathMirror::NONE,
                    },
                    world,
                )
            }
            "svg-raw" => {
                self.session.count(
                    Row {
                        what: "SVG layers",
                        unit: "",
                        how: "Left out",
                        part: Part::Layers,
                    },
                    1,
                );
                self.links_left_out(&shape);
                return false;
            }
            _ => {
                self.session.count(UNKNOWN_LAYERS, 1);
                self.links_left_out(&shape);
                return false;
            }
        };
        self.session.push(Operation::CreateNode {
            id,
            parent,
            index,
            kind: node_kind,
            transform: Some(parent_world.inverse() * world),
            name: Some(str_of(&shape, "name").to_owned()),
        });
        self.nodes.insert(sid.to_owned(), id);
        let links = crate::foreign::prototype_in::penpot(&shape, &mut self.session.tally);
        if !links.is_empty() {
            self.links.push((id, links));
        }
        if b_of(&shape, "hidden") {
            self.session
                .push(Operation::SetVisible { id, visible: false });
        }
        if b_of(&shape, "blocked") {
            self.session.push(Operation::SetLocked { id, locked: true });
        }
        if kind == "frame" {
            self.board(id, &shape);
        }
        self.style(id, &shape, kind, size);
        self.exports(id, &shape);
        if let Some(brush) = ink {
            self.session.push(Operation::SetFills {
                id,
                fills: keyed_by_position([Fill {
                    brush,
                    visible: true,
                }]),
            });
            // Bound to its typography while the first run is still drawn as it.
            let content = shape.get("content").unwrap_or(&Value::Null);
            let first = paragraphs(content).first().and_then(|p| kids(p).first());
            if let Some(leaf) = first
                && let Some((style, typed)) =
                    self.typographies
                        .get(either_str(leaf, "typographyRefId", "typography-ref-id"))
                && *typed == crate::style::type_part(&leaf_style(leaf))
            {
                let style = *style;
                self.session.push(Operation::SetTypeStyle {
                    id,
                    style: Some(style),
                });
            }
        }
        if kind == "image" {
            let media = shape.get("metadata").map(|m| str_of(m, "id").to_owned());
            match media.and_then(|m| self.picture(&m)) {
                // Penpot stretches an image layer's picture onto its box.
                Some(image) => self.session.push(Operation::SetFills {
                    id,
                    fills: keyed_by_position([Fill {
                        brush: fitted_brush(image, ImageFit::Crop).into(),
                        visible: true,
                    }]),
                }),
                None => self.session.count(PICTURES_UNREAD, 1),
            }
        }
        let children = child_ids(&shape);
        let mut placed = 0;
        let barred = self.barred;
        self.barred |= kind == "bool";
        for child in &children {
            placed += usize::from(self.shape(child, id, placed, world, depth + 1));
        }
        self.barred = barred;
        // A masked group's first shape is its mask, unless it is or holds a
        // board, which a mask may not.
        if kind == "group"
            && b_of(&shape, "maskedGroup")
            && let Some(first) = children.first()
            && let Some(&mask) = self.nodes.get(first)
        {
            if self.holds_board(first) {
                self.session.count(
                    Row {
                        what: "Boards used as masks",
                        unit: "",
                        how: "Left unmasked",
                        part: Part::Layers,
                    },
                    1,
                );
            } else {
                self.session.push(Operation::SetMask {
                    id: mask,
                    mask: true,
                });
            }
        }
        true
    }

    /// Whether shape `sid` is a board or holds one within [`MAX_NESTING`] levels,
    /// read off the file so it answers before the shapes' nodes are committed.
    /// Level by level, each shape once: a file listing a child twice at every
    /// level would otherwise be walked exponentially.
    fn holds_board(&self, sid: &str) -> bool {
        let mut seen: FxHashSet<String> = FxHashSet::default();
        let mut level = vec![sid.to_owned()];
        for _ in 0..=MAX_NESTING {
            let mut next = Vec::new();
            for id in level {
                let Some(shape) = self.shapes.get(&id) else {
                    continue;
                };
                if str_of(shape, "type") == "frame" {
                    return true;
                }
                if seen.insert(id) {
                    next.extend(child_ids(shape));
                }
            }
            if next.is_empty() {
                break;
            }
            level = next;
        }
        false
    }

    /// A shape's `exports` (`{type, scale, suffix}`) as its export settings, the
    /// suffix through `ExportSpec::take_foreign_suffix`: the marker Mastik derives
    /// is left for it to add, and a raster named without one is counted. A format
    /// Mastik cannot write is counted and left out.
    fn exports(&mut self, id: NodeId, shape: &Value) {
        let mut exports = Vec::new();
        for e in arr(shape, "exports") {
            let format = match str_of(e, "type").trim_start_matches(':') {
                "png" => ExportFormat::Png,
                "jpeg" | "jpg" => ExportFormat::Jpeg,
                "webp" => ExportFormat::Webp,
                "svg" => ExportFormat::Svg,
                "pdf" => ExportFormat::Pdf,
                _ => {
                    self.session.count(EXPORT_FORMATS, 1);
                    continue;
                }
            };
            let scale = ExportScale::times(num_or(e, "scale", 1.0)).unwrap_or_default();
            let mut spec = ExportSpec::new(format, scale);
            if spec.take_foreign_suffix(str_of(e, "suffix")) {
                self.session.count(EXPORT_NAMES, 1);
            }
            exports.push(spec);
        }
        self.session.push_exports(id, exports);
    }

    /// A shape's paints, effects, opacity and blend onto `id`. A text's colour
    /// lives in its runs; its node fill is the first run's.
    fn style(&mut self, id: NodeId, shape: &Value, kind: &str, size: Size) {
        let o = num_or(shape, "opacity", 1.0);
        if o < 1.0 {
            self.session.push(Operation::SetOpacity {
                id,
                opacity: o as f32,
            });
        }
        let blend = blend_mode(str_of(shape, "blendMode"));
        if blend != BlendMode::Normal {
            self.session.push(Operation::SetBlend { id, blend });
        }
        // Penpot lists paints topmost first; Mastik paints in list order.
        if kind != "text" && kind != "image" {
            let fills: Vec<Fill> = arr(shape, "fills")
                .iter()
                .rev()
                .filter_map(|f| {
                    Some(Fill {
                        brush: self.brush(f, "fill", size)?,
                        visible: true,
                    })
                })
                .collect();
            if !fills.is_empty() {
                self.session.push(Operation::SetFills {
                    id,
                    fills: keyed_by_position(fills),
                });
            }
        }
        let strokes: Vec<Stroke> = arr(shape, "strokes")
            .iter()
            .rev()
            .filter_map(|s| {
                let brush = self.brush(s, "stroke", size)?;
                let width = num_or(s, "strokeWidth", 1.0);
                // Penpot's own pattern, which grows with the width; its dots
                // are always round, whatever the stroke's caps.
                let dotted = str_of(s, "strokeStyle") == "dotted";
                let dashes = match str_of(s, "strokeStyle") {
                    "dashed" => vec![
                        num_or(s, "strokeDash", width + 10.0),
                        num_or(s, "strokeGap", width + 10.0),
                    ],
                    "dotted" => vec![0.0, width + 5.0],
                    "mixed" => vec![width + 5.0, width + 5.0, width + 1.0, width + 5.0],
                    _ => Vec::new(),
                };
                let plain = |k: &str| matches!(str_of(s, k), "" | "round" | "square");
                // An arrow or marker cap is the stroke's marker at that end; the
                // cap is the other end's.
                let marked = |k: &str| penpot_marker(str_of(s, k)).is_some();
                if [str_of(s, "strokeCapStart"), str_of(s, "strokeCapEnd")]
                    .contains(&"diamond-marker")
                {
                    self.session.count(
                        Row {
                            what: "Diamond line ends",
                            unit: "strokes",
                            how: "Drawn as squares",
                            part: Part::Layers,
                        },
                        1,
                    );
                }
                if dotted {
                    // Round dots, whatever the caps say.
                } else if !(plain("strokeCapStart") || marked("strokeCapStart"))
                    || !(plain("strokeCapEnd") || marked("strokeCapEnd"))
                {
                    self.session.count(
                        Row {
                            what: "Unknown caps",
                            unit: "strokes",
                            how: "Drawn without them",
                            part: Part::Layers,
                        },
                        1,
                    );
                }
                // A marked end takes the other end's cap, which is all it shows.
                let (start_key, end_key) = match (marked("strokeCapStart"), marked("strokeCapEnd"))
                {
                    (true, false) => ("strokeCapEnd", "strokeCapEnd"),
                    (false, true) => ("strokeCapStart", "strokeCapStart"),
                    _ => ("strokeCapStart", "strokeCapEnd"),
                };
                let cap_of = |k: &str| match str_of(s, k) {
                    _ if dotted => crate::kurbo::Cap::Round,
                    "round" => crate::kurbo::Cap::Round,
                    "square" => crate::kurbo::Cap::Square,
                    _ => crate::kurbo::Cap::Butt,
                };
                let (cap, end_cap) = (cap_of(start_key), cap_of(end_key));
                Some(Stroke {
                    brush,
                    width,
                    width_var: None,
                    join: crate::kurbo::Join::Miter,
                    cap,
                    end_cap: (end_cap != cap).then_some(end_cap),
                    dashes,
                    dash_offset: 0.0,
                    miter_limit: 4.0,
                    dash_fit: false,
                    align: match str_of(s, "strokeAlignment") {
                        "inner" => StrokeAlign::Inside,
                        "outer" => StrokeAlign::Outside,
                        _ => StrokeAlign::Center,
                    },
                    sides: crate::StrokeSides::All,
                    start: penpot_marker(str_of(s, "strokeCapStart")).unwrap_or_default(),
                    end: penpot_marker(str_of(s, "strokeCapEnd")).unwrap_or_default(),
                    marker_size: 1.0,
                    profile: None,
                    trim: crate::node::Trim::FULL,
                    visible: true,
                })
            })
            .collect();
        if !strokes.is_empty() {
            self.session.push(Operation::SetStrokes {
                id,
                strokes: keyed_by_position(strokes),
            });
        }
        if shape
            .get("svgAttrs")
            .and_then(|a| a.get("fillRule"))
            .and_then(Value::as_str)
            == Some("evenodd")
        {
            self.session.push(Operation::SetFillRule {
                id,
                rule: FillRule::EvenOdd,
            });
        }
        let mut effects = Vec::new();
        for s in arr(shape, "shadow") {
            let colour = s.get("color").map_or(Color::BLACK, |c| {
                hex(str_of(c, "color"), opacity(c, "opacity"))
            });
            let shadow = Shadow {
                offset: Vec2::new(num(s, "offsetX"), num(s, "offsetY")),
                blur: num(s, "blur"),
                spread: num(s, "spread"),
                color: colour,
                blend: BlendMode::Normal,
            };
            let kind = if str_of(s, "style") == "inner-shadow" {
                EffectKind::InnerShadow(shadow)
            } else {
                EffectKind::DropShadow(shadow)
            };
            effects.push(Effect {
                visible: !b_of(s, "hidden"),
                ..Effect::new(kind)
            });
        }
        // A background blur sits under its own key in current files, typed under
        // `blur` in older ones.
        let blurs = ["blur", "backgroundBlur"]
            .into_iter()
            .filter_map(|k| shape.get(k).filter(|b| b.is_object()));
        for blur in blurs {
            // Penpot draws a background blur at half its value, as Mastik draws a
            // radius, but a layer blur's value is the deviation itself.
            let value = num(blur, "value");
            effects.push(Effect {
                visible: !b_of(blur, "hidden"),
                ..Effect::new(match str_of(blur, "type") {
                    "background-blur" => EffectKind::background_blur(value),
                    _ => EffectKind::layer_blur(value / crate::effect::BLUR_DEVIATION),
                })
            });
        }
        if !effects.is_empty() {
            self.session.push(Operation::SetEffects {
                id,
                effects: keyed_by_position(effects),
            });
        }
    }

    /// A fill's or stroke's paint, `key` being `fill` or `stroke`: a colour
    /// (bound to its library colour when it names one), a gradient or a picture.
    fn brush(&mut self, f: &Value, key: &str, size: Size) -> Option<BrushSource> {
        let alpha = opacity(f, &format!("{key}Opacity"));
        if let Some(g) = f
            .get(format!("{key}ColorGradient"))
            .filter(|g| g.is_object())
        {
            return Some(gradient(g, size, alpha).into());
        }
        if let Some(img) = f.get(format!("{key}Image")).filter(|i| i.is_object()) {
            let Some(id) = self.picture(str_of(img, "id")) else {
                self.session.count(PICTURES_UNREAD, 1);
                return None;
            };
            let fit = if b_of(img, "keepAspectRatio") {
                ImageFit::Fill
            } else {
                ImageFit::Crop
            };
            return Some(fitted_brush(id, fit).into());
        }
        let colour = f.get(format!("{key}Color")).and_then(Value::as_str)?;
        if let Some(&(var, own)) = f
            .get(format!("{key}ColorRefId"))
            .and_then(Value::as_str)
            .and_then(|r| self.colours.get(r))
        {
            // Penpot copies the colour's opacity into the fill's; the variable
            // already draws it, so only what the fill adds stays here.
            let alpha = if own > 0.0 {
                (alpha / own).min(1.0)
            } else {
                alpha
            };
            return Some(BrushSource::Bound { var, alpha });
        }
        Some(crate::Brush::Solid(hex(colour, alpha)).into())
    }

    /// The picture a media id names, read once: through the file's media entry
    /// to its stored object, or the object itself.
    fn picture(&mut self, media: &str) -> Option<ImageId> {
        let names = &self.names;
        self.session.picture(media, |archive| {
            let object = names
                .iter()
                .find(|n| n.contains("/media/") && n.ends_with(&format!("{media}.json")))
                .cloned()
                .and_then(|n| archive.entry(&n))
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .map(|m| str_of(&m, "mediaId").to_owned())
                .unwrap_or_else(|| media.to_owned());
            names
                .iter()
                .find(|n| n.starts_with(&format!("objects/{object}.")) && !n.ends_with(".json"))
                .cloned()
                .and_then(|n| archive.entry(&n))
        })
    }

    /// A text shape's node and the paint its first run draws in, read as a
    /// shape's fill is (a colour, a library colour, a gradient or a picture): its
    /// paragraphs joined by line breaks, the first run as the default and later
    /// runs as spans. A later run's own colour is a span; a later run's gradient
    /// or picture has no span to go in, and is counted.
    fn text_kind(&mut self, shape: &Value) -> (NodeKind, BrushSource) {
        let content = shape.get("content").cloned().unwrap_or(Value::Null);
        let size = box_size(shape);
        let ink = paragraphs(&content)
            .first()
            .and_then(|p| kids(p).first())
            .and_then(|leaf| arr(leaf, "fills").first().cloned())
            .and_then(|f| self.brush(&f, "fill", size))
            .unwrap_or_else(|| crate::Brush::Solid(Color::BLACK).into());
        let mut unpainted = 0;
        let mut text = String::new();
        let mut runs: Vec<(std::ops::Range<usize>, TextStyle, Option<Color>)> = Vec::new();
        let mut align = TextAlign::Start;
        for (p, paragraph) in paragraphs(&content).into_iter().enumerate() {
            if p > 0 {
                text.push('\n');
            }
            if p == 0 {
                align = match either_str(paragraph, "textAlign", "text-align") {
                    "center" => TextAlign::Center,
                    "right" => TextAlign::End,
                    "justify" => TextAlign::Justify,
                    _ => TextAlign::Start,
                };
            }
            for leaf in kids(paragraph) {
                let s = leaf.get("text").and_then(Value::as_str).unwrap_or("");
                let start = text.len();
                text.push_str(s);
                let mut style = leaf_style(leaf);
                if style.line_height.is_none() {
                    style.set(CharAttr::LineHeight(line_height(paragraph)));
                }
                *self
                    .session
                    .families
                    .entry(style.font_family.clone())
                    .or_default() += 1;
                let fill = arr(leaf, "fills").first();
                let painted = fill.is_some_and(|f| {
                    ["fillColorGradient", "fillImage"]
                        .iter()
                        .any(|k| f.get(*k).is_some_and(Value::is_object))
                });
                if painted && !runs.is_empty() {
                    unpainted += 1;
                }
                let colour = fill.filter(|_| !painted).and_then(|f| {
                    f.get("fillColor")
                        .and_then(Value::as_str)
                        .map(|c| hex(c, opacity(f, "fillOpacity")))
                });
                runs.push((start..text.len(), style, colour));
            }
        }
        if unpainted > 0 {
            self.session.count(
                Row {
                    what: "Gradient and picture fills on later text runs",
                    unit: "runs",
                    how: "Drawn in the text's first fill",
                    part: Part::Layers,
                },
                unpainted,
            );
        }
        let default = runs.first().map(|r| r.1.clone()).unwrap_or_default();
        let first = runs.first().and_then(|r| r.2);
        let mut spans = CharSpans::default();
        for (range, style, colour) in &runs {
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
            ] {
                spans.set(range.clone(), attr, &default);
            }
            let c = colour.filter(|c| Some(*c) != first);
            spans.set(range.clone(), CharAttr::Color(c), &default);
        }
        let kind = NodeKind::Text {
            content: text,
            style: Box::new(default),
            spans,
            para_spans: ParaSpans::default(),
            paragraph: ParagraphStyle {
                align,
                ..ParagraphStyle::default()
            },
            block: BlockStyle {
                vertical_align: match either_str(&content, "verticalAlign", "vertical-align") {
                    "center" => VerticalAlign::Middle,
                    "bottom" => VerticalAlign::Bottom,
                    _ => VerticalAlign::Top,
                },
                ..BlockStyle::default()
            },
            sizing: match str_of(shape, "growType") {
                "auto-width" => TextSizing::Auto,
                "auto-height" => TextSizing::AutoHeight(size.width),
                _ => TextSizing::Fixed(size),
            },
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        };
        (kind, ink)
    }

    /// Main components become components; an instance whose every copy finds
    /// the main shape it copies is linked to it, node by node.
    fn components(&mut self) -> Result<(), PenpotError> {
        let mut ops = Vec::new();
        let mut mains: FxHashSet<NodeId> = FxHashSet::default();
        for (sid, shape) in &self.shapes {
            if b_of(shape, "mainInstance")
                && let Some(&id) = self.nodes.get(sid)
            {
                mains.insert(id);
            }
        }
        // A main inside another main cannot be one here.
        let inside = |doc: &Document, id: NodeId, mains: &FxHashSet<NodeId>| {
            doc.ancestors(id).any(|a| mains.contains(&a))
        };
        let nested: Vec<NodeId> = mains
            .iter()
            .copied()
            .filter(|&m| inside(&self.session.doc, m, &mains))
            .collect();
        for m in &nested {
            mains.remove(m);
        }
        if !nested.is_empty() {
            self.session.count(
                Row {
                    what: "Main components inside other components",
                    unit: "",
                    how: "Kept as plain layers",
                    part: Part::Components,
                },
                nested.len(),
            );
        }
        for &m in &mains {
            if matches!(
                self.session.doc.get(m).map(|n| n.kind()),
                Some(NodeKind::Artboard { .. } | NodeKind::Group)
            ) {
                ops.push(Operation::SetComponent {
                    id: m,
                    component: true,
                });
            }
        }
        // Each instance's copies, grouped under the root they belong to.
        let mut instances: BTreeMap<String, Vec<(NodeId, NodeId)>> = BTreeMap::new();
        let mut broken: FxHashSet<String> = FxHashSet::default();
        for (sid, shape) in &self.shapes {
            if b_of(shape, "mainInstance") {
                continue;
            }
            let Some(source) = shape.get("shapeRef").and_then(Value::as_str) else {
                continue;
            };
            let Some(&id) = self.nodes.get(sid) else {
                continue;
            };
            let root = self.instance_root(sid);
            match self.nodes.get(source) {
                Some(&target) => instances.entry(root).or_default().push((id, target)),
                None => {
                    broken.insert(root);
                }
            }
        }
        let (mut unlinked, mut linked) = (0, 0);
        for (root, links) in &instances {
            if broken.contains(root) || links.iter().any(|(_, t)| nested.contains(t)) {
                unlinked += 1;
                continue;
            }
            linked += 1;
            ops.extend(links.iter().map(|&(id, target)| Operation::SetLink {
                id,
                link: Some(target),
            }));
        }
        unlinked += broken
            .iter()
            .filter(|r| !instances.contains_key(*r))
            .count();
        if unlinked > 0 {
            self.session.count(MAIN_MISSING, unlinked);
        }
        // Linked as a whole or not at all: a rule the commit refuses is a whole
        // instance kept plain, not a failed import.
        if self.session.commit(ops.clone()).is_err() {
            let unmade: Vec<Operation> = ops
                .into_iter()
                .filter(|op| matches!(op, Operation::SetComponent { .. }))
                .collect();
            self.session.commit(unmade)?;
            self.session.count(MAIN_UNMATCHED, linked);
        }
        Ok(())
    }

    /// The Penpot id of the instance root `sid` belongs to: the nearest shape at
    /// or above it marked as a component root.
    fn instance_root(&self, sid: &str) -> String {
        let mut at = sid.to_owned();
        for _ in 0..self.shapes.len() {
            let Some(shape) = self.shapes.get(&at) else {
                break;
            };
            if b_of(shape, "componentRoot") {
                return at;
            }
            let parent = str_of(shape, "parentId");
            if parent.is_empty() || parent == ROOT || parent == at {
                break;
            }
            at = parent.to_owned();
        }
        sid.to_owned()
    }
}

/// A shape's children, back to front.
fn child_ids(shape: &Value) -> Vec<String> {
    arr(shape, "shapes")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// A picture's brush at `fit`; `Crop` with the whole picture maps it onto the
/// box exactly, which is how Penpot draws a picture whose aspect is not kept.
fn fitted_brush(id: ImageId, fit: ImageFit) -> crate::Brush {
    let mut brush = image_brush(id);
    if let crate::Brush::Image(b) = &mut brush {
        b.image.fit = fit;
    }
    brush
}

/// A box's size, `selrect`'s for a shape without its own.
fn box_size(shape: &Value) -> Size {
    let w = shape.get("width").and_then(Value::as_f64);
    let h = shape.get("height").and_then(Value::as_f64);
    match (w, h) {
        (Some(w), Some(h)) => Size::new(w.max(0.0), h.max(0.0)),
        _ => shape.get("selrect").map_or(Size::ZERO, |r| {
            Size::new(num(r, "width").max(0.0), num(r, "height").max(0.0))
        }),
    }
}

/// Where a box shape sits on the page: its box at (`x`, `y`) turned by
/// `transform` about the box's centre.
fn box_world(shape: &Value) -> Affine {
    let (x, y) = (num(shape, "x"), num(shape, "y"));
    let size = box_size(shape);
    let c = Vec2::new(x + size.width / 2.0, y + size.height / 2.0);
    Affine::translate(c) * matrix(shape) * Affine::translate(-c) * Affine::translate((x, y))
}

/// Where a shape whose children or outline are in page space sits: at its
/// selection box's corner, unturned.
fn corner_world(shape: &Value) -> Affine {
    let r = shape.get("selrect");
    Affine::translate((
        r.map_or(0.0, |r| num(r, "x")),
        r.map_or(0.0, |r| num(r, "y")),
    ))
}

fn matrix(shape: &Value) -> Affine {
    let Some(t) = shape.get("transform").filter(|t| t.is_object()) else {
        return Affine::IDENTITY;
    };
    Affine::new([
        num_or(t, "a", 1.0),
        num(t, "b"),
        num(t, "c"),
        num_or(t, "d", 1.0),
        num(t, "e"),
        num(t, "f"),
    ])
}

fn radii(shape: &Value) -> RoundedRectRadii {
    let rx = num(shape, "rx");
    let r = |k: &str| shape.get(k).and_then(Value::as_f64).unwrap_or(rx).max(0.0);
    RoundedRectRadii::new(r("r1"), r("r2"), r("r3"), r("r4"))
}

/// A path's outline in the space of `world`: Penpot stores it on the page, as
/// SVG path data or as a list of commands.
fn path_of(shape: &Value, world: Affine) -> Option<BezPath> {
    let mut path = match shape.get("content")? {
        Value::String(d) => BezPath::from_svg(&d.replace("ZZ", "Z")).ok()?,
        Value::Array(commands) => {
            let mut p = BezPath::new();
            for c in commands {
                let params = c.get("params").unwrap_or(&Value::Null);
                let at = |x: &str, y: &str| Point::new(num(params, x), num(params, y));
                match str_of(c, "command") {
                    "move-to" => p.move_to(at("x", "y")),
                    "line-to" => p.line_to(at("x", "y")),
                    "curve-to" => p.curve_to(at("c1x", "c1y"), at("c2x", "c2y"), at("x", "y")),
                    "close-path" => p.close_path(),
                    _ => {}
                }
            }
            p
        }
        _ => return None,
    };
    path.apply_affine(world.inverse());
    Some(path)
}

/// A gradient in a box of `size`: Penpot's points are fractions of the box. A
/// radial one is a circle in those fractions, so an ellipse on a box that is not
/// square, its axis across the start-to-end line `width` times the other.
fn gradient(g: &Value, size: Size, alpha: f32) -> crate::Brush {
    let at = |x: &str, y: &str| Point::new(num(g, x) * size.width, num(g, y) * size.height);
    let unit = |x: &str, y: &str| Point::new(num(g, x), num(g, y));
    let stops: Vec<peniko::ColorStop> = arr(g, "stops")
        .iter()
        .map(|s| peniko::ColorStop {
            offset: num(s, "offset").clamp(0.0, 1.0) as f32,
            color: peniko::color::DynamicColor::from_alpha_color(hex(
                str_of(s, "color"),
                opacity(s, "opacity"),
            )),
        })
        .collect();
    let (start, end) = (at("startX", "startY"), at("endX", "endY"));
    let (s, axis) = (
        unit("startX", "startY"),
        unit("endX", "endY") - unit("startX", "startY"),
    );
    let r = axis.hypot();
    let (gradient, transform) = if str_of(g, "type") == "radial" && r > 1e-9 {
        // The unit circle placed as Penpot's `gradientTransform` places it,
        // then the box's fractions scaled to the box.
        let turn = axis.y.atan2(axis.x) + std::f64::consts::FRAC_PI_2;
        let onto = Affine::scale_non_uniform(size.width, size.height)
            * Affine::translate(s.to_vec2())
            * Affine::rotate(turn)
            * Affine::scale_non_uniform(num_or(g, "width", 1.0) * r, r);
        (peniko::Gradient::new_radial((0.0, 0.0), 1.0), onto)
    } else if str_of(g, "type") == "radial" {
        (
            peniko::Gradient::new_radial((start.x, start.y), 0.0),
            Affine::IDENTITY,
        )
    } else {
        (
            peniko::Gradient::new_linear((start.x, start.y), (end.x, end.y)),
            Affine::IDENTITY,
        )
    };
    // A file's ramp with no stop is read as it is drawn, not refused.
    crate::Brush::Gradient(GradientBrush {
        gradient: gradient.with_stops(stops.as_slice()),
        transform,
        opacity: alpha,
    })
    .repaired_gradient()
}

/// The marker a Penpot stroke cap draws, for its arrow and marker caps; a
/// diamond is read as a square.
fn penpot_marker(cap: &str) -> Option<crate::marker::Marker> {
    use crate::marker::Marker;
    Some(match cap {
        "triangle-arrow" => Marker::Arrow,
        "line-arrow" => Marker::OpenArrow,
        "circle-marker" => Marker::Circle,
        "square-marker" | "diamond-marker" => Marker::Square,
        _ => return None,
    })
}

/// `#rrggbb` at `alpha`.
fn hex(s: &str, alpha: f32) -> Color {
    peniko::color::parse_color(s.trim())
        .map(|c| c.to_alpha_color::<peniko::color::Srgb>())
        .unwrap_or(Color::BLACK)
        .multiply_alpha(alpha)
}

/// An opacity field, `1` when absent.
fn opacity(v: &Value, k: &str) -> f32 {
    num_or(v, k, 1.0).clamp(0.0, 1.0) as f32
}

fn num_or(v: &Value, k: &str, default: f64) -> f64 {
    match v.get(k) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(default),
        // Text attributes are written as strings.
        // `f64::from_str` takes `inf` and `nan`, which no field may hold.
        Some(Value::String(s)) => s
            .trim()
            .trim_end_matches("px")
            .parse()
            .ok()
            .filter(|f: &f64| f.is_finite())
            .unwrap_or(default),
        _ => default,
    }
}

fn num_kv(v: &Value, camel: &str, kebab: &str, default: f64) -> f64 {
    if v.get(camel).is_some() {
        num_or(v, camel, default)
    } else {
        num_or(v, kebab, default)
    }
}

fn kids(v: &Value) -> &[Value] {
    arr(v, "children")
}

/// The paragraphs of a text's content, through its paragraph sets.
fn paragraphs(content: &Value) -> Vec<&Value> {
    kids(content)
        .iter()
        .flat_map(|set| {
            if str_of(set, "type") == "paragraph-set" {
                kids(set).iter().collect::<Vec<_>>()
            } else {
                vec![set]
            }
        })
        .collect()
}

fn line_height(v: &Value) -> Option<Length> {
    let h = num_kv(v, "lineHeight", "line-height", 0.0);
    (h > 0.0).then_some(Length::Em(h))
}

/// The character style a text leaf (or a typography) describes.
fn leaf_style(v: &Value) -> TextStyle {
    let family = match either_str(v, "fontFamily", "font-family") {
        "" | "sourcesanspro" => "Source Sans Pro".to_owned(),
        f => f.to_owned(),
    };
    let weight = num_kv(v, "fontWeight", "font-weight", 400.0) as u16;
    let decoration = either_str(v, "textDecoration", "text-decoration");
    crate::foreign::canonical_style(TextStyle {
        font_family: family,
        font_size: num_kv(v, "fontSize", "font-size", 14.0),
        weight: weight.clamp(1, 1000),
        italic: either_str(v, "fontStyle", "font-style") == "italic",
        letter_spacing: Length::Px(num_kv(v, "letterSpacing", "letter-spacing", 0.0)),
        line_height: line_height(v),
        underline: (decoration == "underline").then(Decoration::default),
        strikethrough: (decoration == "line-through").then(Decoration::default),
        case: match either_str(v, "textTransform", "text-transform") {
            "uppercase" => TextCase::Upper,
            "lowercase" => TextCase::Lower,
            "capitalize" => TextCase::Title,
            _ => TextCase::Original,
        },
        ..TextStyle::default()
    })
}

/// An asset's name with its group path, as Mastik's slash groups.
fn asset_name(v: &Value) -> String {
    let path = str_of(v, "path").trim_matches('/');
    let name = str_of(v, "name");
    if path.is_empty() {
        name.to_owned()
    } else {
        format!("{path}/{name}")
    }
}

fn blend_mode(s: &str) -> BlendMode {
    BlendMode::from_css(s).unwrap_or(BlendMode::Normal)
}
