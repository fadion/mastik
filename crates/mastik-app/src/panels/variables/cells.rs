//! The cell grammar: what a typed cell means, what a cell reads as text, and
//! how one is drawn at rest.

use super::*;

/// A variable's value as a sentence names it: `16`, `#8BA5E0`, `“Sign in”`.
pub(super) fn value_text(v: Value) -> String {
    match v {
        Value::Color(c) => format!("#{}", ui::hex_of(c)),
        Value::Number(x) => number_text(x),
        Value::Boolean(b) => super::binding::bool_word(b).into(),
        Value::String(s) => string_text(&s),
    }
}

/// A typed cell: `--name` aliases another variable of the kind, `not --name`
/// makes a boolean the other's opposite, a colour takes any colour text
/// (`crate::colour_text`, its alpha too), a number takes an expression, and a
/// string takes the text as typed, spaces and all (§15 D1069).
pub(super) fn parse_cell(
    table: &mastik_core::Variables,
    v: &Variable,
    mode: ModeId,
    text: &str,
) -> Result<Cell, String> {
    let typed = text;
    let text = text.trim();
    let (not, text) = match text.strip_prefix("not ") {
        Some(rest) if v.kind == VarKind::Boolean && rest.trim_start().starts_with("--") => {
            (true, rest.trim_start())
        }
        _ => (false, text),
    };
    if let Some(name) = text.strip_prefix("--") {
        let name = name.trim();
        // The cell's own target first: an alias of a kit's variable reads
        // `--name` unqualified, and the document may have its own of that name.
        let current = v
            .cells
            .get(&mode)
            .and_then(Cell::target)
            .and_then(|t| table.get(t))
            .filter(|t| t.name == name);
        // Then its own collection's, then the first other one's by that name.
        let own = table
            .collection_of(v.id)
            .and_then(|c| table.by_name_in(c.id, name));
        let Some(target) = current.or(own).or_else(|| table.by_name(name)) else {
            return Err(format!("No variable is named {name}."));
        };
        if target.kind != v.kind {
            return Err(format!(
                "{name} is a {}, not a {}.",
                target.kind.word(),
                v.kind.word()
            ));
        }
        if table.would_loop(v.id, mode, target.id) {
            return Err(format!(
                "{name} already points to {}. That would loop.",
                v.name
            ));
        }
        return Ok(match not {
            true => Cell::Not(target.id),
            false => Cell::Alias(target.id),
        });
    }
    match v.kind {
        VarKind::Color => parse_colour(text)
            .map(Cell::Color)
            .ok_or_else(|| "A colour is a hex or CSS colour, like 8BA5E0, or --name.".to_string()),
        // Held to the fields' limit: a number variable binds those fields.
        VarKind::Number => crate::ui::field_math::eval(text)
            .filter(|x| x.is_finite())
            .map(|x| Cell::Number(x.clamp(-crate::ui::FIELD_LIMIT, crate::ui::FIELD_LIMIT)))
            .ok_or_else(|| "A number, or --name.".to_string()),
        VarKind::Boolean => parse_bool(text)
            .map(Cell::Boolean)
            .ok_or_else(|| "True or false, --name, or not --name.".to_string()),
        VarKind::String => Ok(Cell::String(typed.to_string())),
    }
}

/// A boolean cell's typed value (§15 D1059): `true`/`false`, `yes`/`no`,
/// `on`/`off` or `1`/`0`, any case.
fn parse_bool(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// Any colour a field reads (`crate::colour_text`); a colour variable carries its
/// own alpha, opaque when none is typed.
fn parse_colour(s: &str) -> Option<Color> {
    Some(crate::colour_text::parse(s)?.color(1.0))
}

/// What a cell shows when it is not being typed into, and what typing starts
/// from.
pub(super) fn cell_text(table: &mastik_core::Variables, cell: &Cell) -> String {
    match cell {
        Cell::Color(c) => {
            let a = (c.components[3] * 255.0).round() as u8;
            if a == 255 {
                ui::hex_of(*c)
            } else {
                format!("{}{a:02X}", ui::hex_of(*c))
            }
        }
        Cell::Number(x) => number_text(*x),
        Cell::Boolean(b) => super::binding::bool_word(*b).into(),
        // Typing starts from the string bare; at rest it is drawn quoted.
        Cell::String(s) => s.clone(),
        Cell::Alias(t) => format!(
            "--{}",
            table.get(*t).map(|v| v.name.as_str()).unwrap_or_default()
        ),
        Cell::Not(t) => format!(
            "not --{}",
            table.get(*t).map(|v| v.name.as_str()).unwrap_or_default()
        ),
    }
}

/// One cell at rest: a colour's swatch and hex, a bare number, an alias's capsule
/// naming its target.
pub(super) fn draw_cell(
    p: &egui::Painter,
    table: &mastik_core::Variables,
    cell: egui::Rect,
    c: &Cell,
) {
    let y = cell.center().y;
    let font = egui::FontId::proportional(ui::SMALL_PT);
    match c {
        Cell::Color(col) => {
            let sw = egui::Rect::from_center_size(
                egui::pos2(cell.left() + 6.0 + 6.0, y),
                egui::vec2(12.0, 12.0),
            );
            swatch(p, sw, *col);
            p.text(
                egui::pos2(sw.right() + 6.0, y + 0.5),
                egui::Align2::LEFT_CENTER,
                cell_text(table, c),
                font,
                theme::text::strong(),
            );
        }
        Cell::Number(x) => {
            p.text(
                egui::pos2(cell.left() + 6.0, y + 0.5),
                egui::Align2::LEFT_CENTER,
                number_text(*x),
                font,
                theme::text::strong(),
            );
        }
        // A string (§15 D1069): quoted, cut at the cell's edge by the painter's
        // clip — the whole string is one click away, in the field.
        Cell::String(s) => {
            p.text(
                egui::pos2(cell.left() + 6.0, y + 0.5),
                egui::Align2::LEFT_CENTER,
                string_text(s),
                font,
                theme::text::strong(),
            );
        }
        // A boolean (§15 D1059): a 12-point box where the colour cell has its
        // swatch, checked when true, then the word.
        Cell::Boolean(b) => {
            // The app's tick box, as a ticked row's; the cell's own hover is its row's.
            let at = egui::pos2(cell.left() + 6.0 + ui::TICK_BOX / 2.0, y);
            ui::paint_tick_box(p, at, *b, false);
            p.text(
                egui::pos2(at.x + ui::TICK_BOX / 2.0 + 6.0, y + 0.5),
                egui::Align2::LEFT_CENTER,
                super::binding::bool_word(*b),
                font,
                theme::text::strong(),
            );
        }
        Cell::Alias(t) | Cell::Not(t) => {
            let name = table.get(*t).map(|t| t.name.clone()).unwrap_or_default();
            // An opposite wears the alias's capsule, its target named after `not`.
            let name = match c {
                Cell::Not(_) => format!("not {name}"),
                _ => name,
            };
            let mut job = egui::text::LayoutJob::simple_singleline(name, font, color::text());
            job.wrap = egui::text::TextWrapping::truncate_at_width(MODE_W - 12.0 - 14.0);
            let galley = p.layout_job(job);
            let w = (galley.size().x + 14.0).min(MODE_W - 12.0);
            let cap = egui::Rect::from_min_size(
                egui::pos2(cell.left() + 6.0, y - 10.0),
                egui::vec2(w, 20.0),
            );
            p.rect_filled(cap, 10, color::text_a(28));
            p.with_clip_rect(cap.shrink2(egui::vec2(7.0, 0.0))).galley(
                egui::pos2(cap.left() + 7.0, y - galley.size().y / 2.0 + 0.5),
                galley,
                color::text(),
            );
        }
    }
}

/// A 12×12 colour chip, the checkerboard under a translucent one — the
/// Fill row's look (§15 D1082).
pub(crate) fn swatch(p: &egui::Painter, rect: egui::Rect, c: Color) {
    let painter = p.with_clip_rect(rect.intersect(p.clip_rect()));
    ui::paint_colour_chip(&painter, rect, ui::color_to_egui(c));
}
