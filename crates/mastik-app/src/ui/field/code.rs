//! The script editor's code field: monospace text inked by runs, a gutter of line numbers,
//! and the problems marked on it.

use super::*;

/// The ink each run of a [`code_editor`]'s text takes, by byte range; the rest
/// is `color::text()`.
pub type CodeInks = Vec<(std::ops::Range<usize>, egui::Color32)>;

/// The type size of code in the script editor and its output.
pub const CODE_PT: f32 = 12.0;

/// Between two lines of code: the line height of [`CODE_PT`] monospace.
pub const CODE_LINE_H: f32 = 19.0;

/// A code row's height within its [`CODE_LINE_H`] line: the caret's and a
/// selection's, a point over the ink each side, so the caret reads as the
/// text's height rather than the line's.
pub const CODE_ROW_H: f32 = 16.0;

/// The line-number gutter's width, its numbers right-aligned in it.
pub const CODE_GUTTER_W: f32 = 44.0;

/// The gutter's line numbers: a point under the code, so they read as margin.
const CODE_GUTTER_PT: f32 = CODE_PT - 1.0;

/// `text` as one run of code at `pt` in a [`CODE_LINE_H`] line, unwrapped, as
/// [`code_editor`] lays out its text: the gutter's numbers, and their baseline.
fn code_line_job(text: &str, pt: f32, ink: egui::Color32) -> egui::text::LayoutJob {
    let mut f = egui::TextFormat::simple(egui::FontId::monospace(pt), ink);
    f.line_height = Some(CODE_LINE_H);
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), f);
    job.wrap.max_width = f32::INFINITY;
    job
}

/// A problem [`code_editor`] marks: its line's number in `ink`, and a squiggle
/// in `ink` under `span` (bytes of the text), or under the line's text.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeMark {
    /// The line, from 0.
    pub line: usize,
    pub span: Option<std::ops::Range<usize>>,
    pub ink: egui::Color32,
}

/// How far [`code_editor`] moves the ink down inside a row (`drop`) and the
/// row down inside its line (`lift`), each to the pixel: the ink centred in a
/// [`CODE_ROW_H`] row, the row centred in a [`CODE_LINE_H`] line.
fn code_row_offsets(ui: &egui::Ui) -> (f32, f32) {
    let ppp = ui.ctx().pixels_per_point();
    let snap = |v: f32| (v.max(0.0) * ppp).round() / ppp;
    let ink_h = ui.fonts_mut(|f| f.row_height(&egui::FontId::monospace(CODE_PT)));
    (
        snap((CODE_ROW_H - ink_h) / 2.0),
        snap((CODE_LINE_H - CODE_ROW_H) / 2.0),
    )
}

/// What [`code_editor`] keeps of its galley: the one epaint laid out, the
/// shift applied as bits, and the shifted copy it draws.
pub(crate) type ShiftedGalley = (
    std::sync::Arc<egui::Galley>,
    [u32; 2],
    std::sync::Arc<egui::Galley>,
);

/// Drop what [`code_editor`] keeps under `id`: its inks, its galleys and the
/// text edit's state. egui never collects temp data, so a caller that moves
/// its editor to a new id calls this for the old one.
pub fn forget_code_editor(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| {
        d.remove::<(u64, std::sync::Arc<CodeInks>)>(id.with("code-inks"));
        d.remove::<ShiftedGalley>(id.with("code-galley"));
        d.remove::<egui::text_edit::TextEditState>(id);
    });
}

/// The script editor's text: monospace at [`CODE_PT`], unwrapped, its runs inked
/// by `inks`, with a gutter of line numbers. Each of `marks` inks its line's
/// number and squiggles its span; the first mark on a line wins its number.
/// `editable` false shows the text for reading. No ground of its own: it fills
/// the pane it is given, which scrolls it.
pub fn code_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    text: &mut String,
    inks: &dyn Fn(&str) -> CodeInks,
    marks: &[CodeMark],
    editable: bool,
) -> egui::text_edit::TextEditOutput {
    let font = egui::FontId::monospace(CODE_PT);
    // The layouter runs every frame, so the inks are worked out once per text
    // and theme and kept under the edit's id.
    let dark = ui.visuals().dark_mode;
    let inks_key = id.with("code-inks");
    let galley_key = id.with("code-galley");
    let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, _wrap: f32| {
        let s = buf.as_str();
        let hash = egui::util::hash((s, dark));
        let held = ui.data(|d| d.get_temp::<(u64, std::sync::Arc<CodeInks>)>(inks_key));
        let runs = match held {
            Some((h, runs)) if h == hash => runs,
            _ => {
                let runs = std::sync::Arc::new(inks(s));
                ui.data_mut(|d| d.insert_temp(inks_key, (hash, runs.clone())));
                runs
            }
        };
        let mut job = egui::text::LayoutJob::default();
        let fmt = |ink| {
            let mut f = egui::TextFormat::simple(font.clone(), ink);
            f.line_height = Some(CODE_LINE_H);
            f
        };
        let mut at = 0;
        for (r, ink) in runs.iter().cloned() {
            if r.start < at
                || r.end > s.len()
                || !s.is_char_boundary(r.start)
                || !s.is_char_boundary(r.end)
            {
                continue;
            }
            job.append(&s[at..r.start], 0.0, fmt(color::text()));
            job.append(&s[r.clone()], 0.0, fmt(ink));
            at = r.end;
        }
        job.append(&s[at..], 0.0, fmt(color::text()));
        job.wrap.max_width = f32::INFINITY;
        let laid = ui.fonts_mut(|f| f.layout_job(job));
        // epaint makes a row the whole line tall, so the caret ran the line's
        // height, and a press just over a line's text could land on the line
        // above. Each row is cut to `CODE_ROW_H` and centred on the ink in its
        // line; a press between rows takes the nearer one. epaint also centres
        // the ink in the line it is given (`line_height`), so each row's glyphs
        // go back to an ascent below its top before `drop` moves them.
        let (drop, lift) = code_row_offsets(ui);
        // The shift copies the galley epaint's cache shares, so the shifted one
        // is kept while epaint hands back that same galley (the text, inks,
        // fonts and scale unchanged) and the shift is the same.
        let shift = [drop.to_bits(), lift.to_bits()];
        if let Some((from, at, shifted)) = ui.data(|d| d.get_temp::<ShiftedGalley>(galley_key))
            && std::sync::Arc::ptr_eq(&from, &laid)
            && at == shift
        {
            return shifted;
        }
        let mut galley = laid.clone();
        let g = std::sync::Arc::make_mut(&mut galley);
        for placed in &mut g.rows {
            placed.pos.y += lift;
            let row = std::sync::Arc::make_mut(&mut placed.row);
            row.size.y = CODE_ROW_H;
            let dy = row
                .glyphs
                .first()
                .map_or(drop, |g| g.font_ascent + drop - g.pos.y);
            for glyph in &mut row.glyphs {
                glyph.pos.y += dy;
            }
            row.visuals.mesh.translate(egui::vec2(0.0, dy));
            row.visuals.mesh_bounds = row.visuals.mesh_bounds.translate(egui::vec2(0.0, dy));
        }
        let kept: ShiftedGalley = (laid, shift, galley.clone());
        ui.data_mut(|d| d.insert_temp(galley_key, kept));
        galley
    };
    let (gutter, out) = ui
        .horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let (gutter, _) =
                ui.allocate_exact_size(egui::vec2(CODE_GUTTER_W, 0.0), egui::Sense::empty());
            let out = egui::TextEdit::multiline(text)
                .id(id)
                .frame(egui::Frame::NONE)
                .code_editor()
                .lock_focus(true)
                .interactive(editable)
                .desired_width(f32::INFINITY)
                .desired_rows(1)
                .margin(egui::Margin::symmetric(10, 0))
                .layouter(&mut layouter)
                .show(ui);
            (gutter, out)
        })
        .inner;
    let p = ui.painter();
    // A code row's baseline is an ascent and `drop` below the row's top (the
    // layouter above), and the numbers are a point smaller: each number is laid
    // out in a line of the same height and moved so its baseline is the code's.
    let first_glyph = |pt: f32| {
        let g = ui.fonts_mut(|f| f.layout_job(code_line_job("0", pt, color::text())));
        g.rows
            .first()
            .and_then(|r| r.row.glyphs.first())
            .map_or((0.0, 0.0), |gl| (gl.pos.y, gl.font_ascent))
    };
    let lift = first_glyph(CODE_PT).1 + code_row_offsets(ui).0 - first_glyph(CODE_GUTTER_PT).0;
    // Only the rows in view get a number; the rest are counted past.
    let shown = ui.clip_rect().expand(CODE_LINE_H).y_range();
    let mut line = 0usize;
    let mut starts = true;
    for row in &out.galley.rows {
        let top = out.galley_pos.y + row.rect().top();
        let y = out.galley_pos.y + row.rect().center().y;
        if starts && !shown.contains(y) {
            line += 1;
        } else if starts {
            let ink = marks
                .iter()
                .find(|m| m.line == line)
                .map_or_else(theme::text::faint, |m| m.ink);
            let number = ui.fonts_mut(|f| {
                f.layout_job(code_line_job(&(line + 1).to_string(), CODE_GUTTER_PT, ink))
            });
            p.galley(
                egui::pos2(gutter.right() - 10.0 - number.size().x, top + lift),
                number,
                ink,
            );
            let r = row.rect().translate(out.galley_pos.to_vec2());
            for m in marks.iter().filter(|m| m.line == line) {
                let (a, b) = match &m.span {
                    Some(s) if s.end <= text.len() => {
                        let x = |b: usize| {
                            let c = text.get(..b).map_or(0, |t| t.chars().count());
                            out.galley
                                .pos_from_cursor(egui::text::CCursor::new(c))
                                .left()
                                + out.galley_pos.x
                        };
                        // An empty span (the end of the text) still shows a mark.
                        (x(s.start), x(s.end).max(x(s.start) + CODE_PT / 2.0))
                    }
                    _ if row.row.glyphs.is_empty() => continue,
                    _ => (r.left(), r.right()),
                };
                // In the line's air under the row, clear of the descenders.
                paint_squiggle_in(
                    p,
                    egui::pos2(a, r.bottom()),
                    egui::pos2(b, r.bottom()),
                    m.ink,
                );
            }
            line += 1;
        }
        starts = row.ends_with_newline;
    }
    out
}
