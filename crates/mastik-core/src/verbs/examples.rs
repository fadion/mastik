//! A value of each model type in the form a parameter of it takes, which a
//! caller is shown when the form cannot be guessed.

use super::*;

/// A value of the model type `model` names, in the form a parameter of it takes:
/// what a caller is shown, since a serde form cannot be guessed (a rectangle
/// needs its `corner_radii`, an image brush its `sampler`). `None` for a name no
/// parameter uses.
pub fn example(model: &str) -> Option<Value> {
    use crate::effect::{EffectKind, Shadow};
    use crate::export::{ExportFormat, ExportScale};
    use crate::typography::CharAttr;
    use kurbo::{Size, Vec2};
    use peniko::Color;

    fn json<T: serde::Serialize>(v: &T) -> Value {
        serde_json::to_value(v).unwrap_or_default()
    }
    let rect = NodeKind::Rect {
        size: Size::new(120.0, 80.0),
        corner_radii: kurbo::RoundedRectRadii::from_single_radius(8.0),
        corner_smoothing: 0.0,
    };
    let fill = Fill {
        brush: crate::Brush::Solid(Color::from_rgb8(0x33, 0x66, 0xcc)).into(),
        visible: true,
    };
    let gradient_fill = Fill {
        brush: crate::Brush::Gradient(crate::GradientBrush {
            gradient: peniko::Gradient::new_linear((0.0, 0.0), (0.0, 80.0)).with_stops(
                [
                    Color::from_rgb8(0x33, 0x66, 0xcc),
                    Color::from_rgba8(0x33, 0x66, 0xcc, 0),
                ]
                .as_slice(),
            ),
            transform: Affine::IDENTITY,
            opacity: 1.0,
        })
        .into(),
        visible: true,
    };
    let image_fill = Fill {
        brush: crate::image::image_brush(crate::image::ImageId("<add_image's id>".into())).into(),
        visible: true,
    };
    Some(match model {
        "Affine" => json(&Affine::translate((40.0, 24.0))),
        "BlockStyle" => json(&BlockStyle::default()),
        "CharSpans" => {
            let mut spans = CharSpans::default();
            spans.set(0..5, CharAttr::Weight(700), &TextStyle::default());
            json(&spans)
        }
        // Filled in, since a default flex writes as `{}` and shows no field.
        "Display" => serde_json::json!({ "Flex": {
            "direction": "Row",
            "align_items": "Center",
            "justify_content": "SpaceBetween",
            "gap": 12,
            "padding": [16, 24],
        } }),
        "GeometryPatch" => json(&GeometryPatch::Size(Size::new(200.0, 100.0))),
        // Filled in, since a default one writes as `{}`.
        "Insets" => serde_json::json!({ "top": { "Px": 12 }, "right": { "Px": 12 } }),
        // `FitContent` is the hug agents look for; `Auto` keeps a frame's own size.
        "LayoutItem" => serde_json::json!({
            "width": { "Px": 320 },
            "height": "FitContent",
            "grow": 1,
        }),
        "NodeKind" => json(&rect),
        // Filled in, since a default one writes as `{}`.
        "ParagraphStyle" => serde_json::json!({ "align": "Center", "spacing": "12px" }),
        "Pivot" => json(&Pivot::Normalized(Vec2::new(0.5, 0.5))),
        "TextStyle" => serde_json::json!({
            "font_family": "Inter",
            "font_size": 16,
            "weight": 600,
            "italic": false,
            "line_height": "22px",
            "letter_spacing": "-0.2px",
            "color": "#12352a",
            "case": "Upper",
        }),
        "[CharAttr]" => json(&vec![
            CharAttr::Weight(700),
            CharAttr::Size(24.0),
            CharAttr::LetterSpacing(Length::Em(0.02)),
        ]),
        "Cell" => json(&Cell::Color(Color::from_rgb8(0x33, 0x66, 0xcc))),
        "StyleValue" => serde_json::json!({ "fills": [json(&fill)] }),
        "BoundField" => json(&build::BoundField::Fill(0)),
        "Color" => json(&Color::from_rgb8(0x1f, 0x3a, 0x5f)),
        "[Hex]" => serde_json::json!(["#203b5eff", "#1e395fff"]),
        "[Node]" => serde_json::json!(["7e5b:12", "7e5b:40"]),
        "Props" => serde_json::json!({
            "name": "Title",
            "fills": ["#12352a"],
            "size": { "width": 320.0, "height": 48.0 },
            "at": [120.0, 96.0],
        }),
        "Scope" => serde_json::json!(["corner", "spacing"]),
        "PropValue" => Value::Bool(true),
        "[ParaAttr]" => json(&vec![
            ParaAttr::Spacing(Length::Px(12.0)),
            ParaAttr::IndentStart(Length::Px(24.0)),
        ]),
        // Written in the short forms, so the example shows them.
        "Tree" => serde_json::json!({
            "kind": { "Artboard": { "size": { "width": 320, "height": 200 } } },
            "name": "Card",
            "fills": ["#ffffff"],
            "display": { "Flex": { "direction": "Column", "gap": 12, "padding": 16 } },
            "children": [
                {
                    "kind": { "Rect": { "size": { "width": 288, "height": 96 }, "corner_radii": 8 } },
                    "name": "Picture",
                    "fills": ["#3366cc"],
                    "effects": [{ "kind": { "type": "drop_shadow", "offset": [0, 6], "blur": 14, "spread": 0, "color": "#12352a2e" } }],
                },
                {
                    "kind": { "Text": {
                        "content": "Hello",
                        "sizing": { "AutoHeight": 288 },
                        "paragraph": { "align": "Center" },
                        "style": { "font_family": "Inter", "font_size": 16, "weight": 600, "line_height": "22px" },
                    } },
                    "fills": ["#12352a"],
                },
            ],
        }),
        "[Effect]" => json(&vec![
            Effect::new(EffectKind::DropShadow(Shadow::default())),
            Effect::new(EffectKind::BackgroundBlur {
                radius: 24.0,
                ramp: Some(crate::effect::BlurRamp::down(0.0)),
            }),
        ]),
        "[ExportSpec]" => json(&vec![ExportSpec::new(
            ExportFormat::Png,
            ExportScale::default(),
        )]),
        // A solid, a gradient and a picture: the variants agents write most.
        "Brush" => serde_json::json!([
            json(&fill)["brush"],
            json(&gradient_fill)["brush"],
            json(&image_fill)["brush"],
        ]),
        "Gradient" => json(&gradient_fill)["brush"].clone(),
        "[Fill]" => json(&vec![fill, gradient_fill, image_fill]),
        "[Stroke]" => json(&vec![Stroke::default()]),
        "[LayoutGrid]" => serde_json::json!([
            { "axis": "Columns", "count": 4, "gutter": 24, "margin": 32 },
            { "axis": "Rows", "count": 8, "align": "Start", "size": 64, "visible": false },
        ]),
        "[Guide]" => serde_json::json!([
            { "axis": "vertical", "position": 160 },
            { "axis": "horizontal", "position": 80, "color": "#0a84ff" },
        ]),
        "Quad" => serde_json::json!([[0, 0], [200, -20], [200, 120], [0, 100]]),
        "RepeatLine" => serde_json::json!({ "count": 4, "gap": 8, "down": true }),
        "RepeatGrid" => serde_json::json!({ "cols": 3, "rows": 2, "gap": [8, 8] }),
        "ChartTable" => json(&crate::chart::Chart::sample(crate::chart::ChartKind::Column).table),
        "ChartMapping" => {
            json(&crate::chart::Chart::sample(crate::chart::ChartKind::Column).mapping)
        }
        "ChartOptions" => serde_json::json!({
            "bars": { "stacking": "Stacked", "radius": 4.0 },
            "legend": { "position": "Bottom" },
        }),
        "ChartColours" => serde_json::json!({ "Revenue": "#3b82f6" }),
        "ChartSeries" => serde_json::json!({ "Revenue": { "dash": "Dashed", "point": "Square" } }),
        "ChartHighlight" => serde_json::json!({
            "target": { "Categories": ["Apr"] }, "others": "Muted",
        }),
        "[ChartReference]" => serde_json::json!([
            { "id": 1, "at": { "Value": 2600 }, "label": "Target {value}", "colour": "#c0392b" },
            { "id": 2, "at": { "Stat": { "stat": "Average", "of": null } }, "label": "Average" },
        ]),
        "[Reaction]" => serde_json::json!([
            { "trigger": "Click", "actions": [{ "Navigate": { "to": "7e5b:40" } }] },
            { "trigger": "HoverWhile", "actions": [{ "ChangeState": {
                "instance": "7e5b:12", "to": "7e5b:31", "transition": "SmartAnimate" } }] },
            { "trigger": "Click", "actions": [{ "OpenOverlay": { "overlay": "7e5b:52",
                "settings": { "position": "BottomCentre" } } }] },
            { "trigger": "Click", "actions": [{ "Conditional": {
                "branches": [{ "when": "{Count} < 9", "actions": [{ "SetVariable": {
                    "var": "7e5b:9", "change": { "Set": { "to": "{Count} + 1" } } } }] }],
                "otherwise": ["Back"] } }] },
        ]),
        "LayerPlay" => serde_json::json!({
            "scroll": "Horizontal", "snap": "Children", "snap_align": "Centre",
            "follow": { "axis": "Vertical", "range": "Parent", "release": "Snaps",
                "points": [{ "name": "Open", "x": 0, "y": 0 }, { "name": "Peek", "x": 0, "y": 180 }] },
            "scroll_effect": { "from": 0, "to": 200,
                "props": [{ "prop": "Opacity", "start": 1, "end": 0 }] },
        }),
        "PlayExport" => serde_json::json!({
            "flows": [{ "page": "7e5b:1", "flow": "7e5b:20" }],
            "device_frame": false, "scaling": "Fit",
        }),
        // Modes and values by id here; a document's call also takes their names,
        // a mode as `Collection: Mode` and the values as a map.
        "[Flow]" => serde_json::json!([{
            "name": "Checkout", "start": "7e5b:40",
            "modes": ["7e5b:3"], "values": [["7e5b:9", { "number": 2 }]],
        }]),
        "DragPoint" => serde_json::json!({ "name": "Peek", "x": 0, "y": 180 }),
        "Transition" => serde_json::json!({
            "kind": "Push", "direction": "Left",
            "timing": { "Ease": { "curve": "EaseOut", "ms": 300 } },
        }),
        "Timing" => serde_json::json!({ "Ease": { "curve": "EaseOut", "ms": 300 } }),
        "PagePlay" => serde_json::json!({
            "scaling": "Fit",
            "transition": { "kind": "Push", "direction": "Right" },
        }),
        "Timeline" => motion::timeline_example(),
        "InstanceClock" => motion::clock_example(),
        "[Key]" => motion::keys_example(),
        "TrackProperty" => serde_json::json!("Opacity"),
        "TableRows" => serde_json::json!([["Linen", "12"], ["Wool", "18"]]),
        "[ColumnName]" => serde_json::json!(["Name", "Price"]),
        "[TableCell]" => serde_json::json!([{ "row": 1, "column": "Price", "value": "14" }]),
        "[TableRow]" => serde_json::json!([{ "Name": "Silk", "Price": "30" }]),
        "[RowNumber]" => serde_json::json!([3]),
        "[Ms]" => serde_json::json!([0, 300]),
        "TableColumns" => serde_json::json!({
            "add": ["Stock"], "rename": { "Price": "Price (€)" }, "delete": ["Notes"],
        }),
        "ListRows" => serde_json::json!({ "first": 3 }),
        "ListFill" => serde_json::json!({ "Title": "Name" }),
        "ListFilter" => serde_json::json!({
            "tests": [{ "column": "Price", "op": "less", "value": "20" }],
        }),
        "ListSort" => serde_json::json!([{ "column": "Price", "descending": true }]),
        _ => return None,
    })
    .map(|mut v| {
        // Shown in the short forms, which are the ones worth writing.
        if !as_written(model) {
            loose::tighten(model_key(model, ""), &mut v);
        }
        v
    })
}

/// Values of `model` shown after `example`'s, where one value cannot show every
/// form: a style's value is paints, a text or layout style, or a chart's look.
pub fn more_examples(model: &str) -> Vec<Value> {
    match model {
        "StyleValue" => vec![
            serde_json::json!({ "chart": chart_look_example() }),
            serde_json::json!({ "effects": [
                { "type": "background_blur", "radius": 24,
                  "ramp": { "end": 0, "angle": 90, "ease": "smooth" } },
                { "type": "texture", "size": 2, "amount": 4, "seed": 1, "detail": 3 },
                { "type": "glass", "blur": 16, "frost": 0.1, "bend": 0.3, "depth": 12,
                  "rim": { "angle": 135, "width": 1, "color": "#ffffff99" } },
            ] }),
        ],
        // A fill's colour, by the fill's item id as the snapshot's `fills` read it.
        "TrackProperty" => vec![
            serde_json::json!({ "Fill": "7e5b:12" }),
            serde_json::json!("Radius"),
        ],
        _ => Vec::new(),
    }
}

/// A chart style's value under its `chart` key: the look alone, so no stacking,
/// unlike `ChartOptions`'s example.
pub(super) fn chart_look_example() -> Value {
    serde_json::json!({
        "bars": { "radius": 4.0 },
        "legend": { "position": "Bottom" },
    })
}
