//! The paint verbs: fills, strokes and effects, colours merged as Colour review
//! merges them, and export settings.

use super::*;

/// Answers `set_fills`.
pub(super) fn set_fills(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let ids = painted(ctx, a)?;
    let fills = a.model::<Vec<Fill>>("fills")?;
    let done = Done::edit(match build::shared_fills(ctx.doc, &ids) {
        build::PaintShown::List(anchor) => {
            let edited = rekeyed(ctx, &anchor, fills);
            build::retarget_fills_all(ctx.doc, &ids, &anchor, &edited, ctx.ids)
        }
        build::PaintShown::Mixed => build::set_fills_all(ctx.doc, &ids, &fills, ctx.ids),
    });
    // A boolean draws its outline in its own paint, never its operands'.
    let boolean = ids.iter().find_map(|id| {
        let parent = ctx.doc.get(*id)?.parent()?;
        matches!(ctx.doc.get(parent)?.kind(), NodeKind::Boolean { .. }).then_some(parent)
    });
    Ok(match boolean {
        Some(b) => done.saying(format!(
            "A boolean's operand draws no paint of its own: the boolean `{}` paints the shape",
            b.to_wire()
        )),
        None => done,
    })
}

/// Answers `set_strokes`.
pub(super) fn set_strokes(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let ids = painted(ctx, a)?;
    let strokes = a.model::<Vec<Stroke>>("strokes")?;
    Ok(Done::edit(match build::shared_strokes(ctx.doc, &ids) {
        build::PaintShown::List(anchor) => {
            let edited = rekeyed(ctx, &anchor, strokes);
            build::retarget_strokes_all(ctx.doc, &ids, &anchor, &edited, ctx.ids)
        }
        build::PaintShown::Mixed => build::set_strokes_all(ctx.doc, &ids, &strokes, ctx.ids),
    }))
}

/// Answers `set_effects`.
pub(super) fn set_effects(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let ids = existing_layers(ctx, a)?;
    let effects = a.model::<Vec<Effect>>("effects")?;
    Ok(Done::edit(build::set_effects_all(
        ctx.doc, &ids, &effects, ctx.ids,
    )))
}

/// Answers `merge_colours`.
pub(super) fn merge_colours(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::color_review::{self, Group};
    let parse = |param: &'static str, s: &str| {
        peniko::color::parse_color(s.trim())
            .map(|c| {
                c.to_alpha_color::<peniko::color::Srgb>()
                    .to_rgba8()
                    .to_u8_array()
            })
            .map_err(|_| a.invalid(param, format!("`{s}` is no colour")))
    };
    let into = parse("into", a.text("into").unwrap_or_default())?;
    let from = a
        .model::<Vec<String>>("colours")?
        .iter()
        .map(|s| parse("colours", s))
        .collect::<Result<Vec<_>, _>>()?;
    let scope = match a.get("nodes") {
        Some(_) => Some(a.nodes("nodes")?),
        None => None,
    };
    let roots = color_review::roots(ctx.doc, scope.as_deref());
    let census = color_review::census(ctx.doc, &roots);
    let raw = |i: usize| {
        census[i]
            .is_raw()
            .then(|| census[i].color.to_rgba8().to_u8_array())
    };
    // A variable that is this colour first, as Colour review's default
    // target: the raw paints are then bound to it.
    let bound: Vec<usize> = (0..census.len())
        .filter(|i| !census[*i].is_raw() && census[*i].color.to_rgba8().to_u8_array() == into)
        .collect();
    let target = match bound.as_slice() {
        [one] => *one,
        [] => (0..census.len())
            .find(|i| raw(*i) == Some(into))
            .ok_or_else(|| a.invalid("into", "no paint in scope is this colour"))?,
        _ => {
            return Err(a.invalid(
                "into",
                "several variables are this colour; bind the paints with `bind_variable`",
            ));
        }
    };
    let mut members = vec![target];
    members.extend(
        (0..census.len()).filter(|i| *i != target && raw(*i).is_some_and(|b| from.contains(&b))),
    );
    if members.len() < 2 {
        return Err(VerbError::Nothing("none of the colours is used in scope"));
    }
    let merged = color_review::merge(ctx.doc, &roots, &census, &Group { members }, 0);
    if merged.uses == 0 && merged.locked > 0 {
        return Err(VerbError::Nothing("every place is on a locked layer"));
    }
    if merged.uses == 0 {
        return Err(VerbError::Nothing(
            "every place is that colour already where no variable binds: a text's runs or colour, a gradient stop, a shadow",
        ));
    }
    let locked = match merged.locked {
        0 => String::new(),
        n => format!(
            "; {} on locked layers left alone",
            plural(n, "place", "places")
        ),
    };
    Ok(Done::edit(merged.tx).saying(format!(
        "Merged {} on {}{locked}",
        plural(merged.uses, "place", "places"),
        plural(merged.layers, "layer", "layers"),
    )))
}

/// Answers `set_exports`.
pub(super) fn set_exports(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let exports = a.model::<Vec<ExportSpec>>("exports")?;
    let mut ops = Vec::new();
    // One id for a row past any layer's end, shared across the layers, as
    // the Export card gives a row added over a selection.
    let mut fresh = PastTheEnd::default();
    for id in existing_layers(ctx, a)? {
        let own = node(ctx, id)?.exports().to_vec();
        let exports = rekey_by_position(&own, exports.clone(), &mut fresh, ctx.ids);
        ops.push(Operation::SetExports { id, exports });
    }
    Ok(Done::ops(ops))
}

/// Answers `fix_contrast`.
pub(super) fn fix_contrast(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::contrast::{Fix, Level};
    let level = match a.choice("level") {
        Some("aaa") => Level::Aaa,
        Some("apca") => Level::Apca,
        _ => Level::Aa,
    };
    let named = match (
        a.model_opt::<peniko::Color>("colour")?,
        a.id_opt::<VarId>("variable")?,
    ) {
        (Some(_), Some(_)) => {
            return Err(a.invalid("variable", "give a colour or a variable, not both"));
        }
        (Some(c), None) => Some(Fix::Colour(c)),
        (None, Some(v)) => {
            let var = ctx
                .doc
                .variables()
                .get(v)
                .ok_or_else(|| a.invalid("variable", "no variable has that id"))?;
            if var.kind != VarKind::Color {
                return Err(a.invalid("variable", "not a colour variable"));
            }
            Some(Fix::Var(v))
        }
        (None, None) => None,
    };
    let nodes = a.nodes("nodes")?;
    for id in &nodes {
        node(ctx, *id)?;
    }
    let probe = ctx
        .contrast
        .as_mut()
        .ok_or(VerbError::Nothing("this caller cannot measure contrast"))?;
    let measured = probe.measure(ctx.doc, &nodes, level);
    // What was given and is left unfixed for a reason other than passing.
    let named_as = |id: NodeId, why: &str| {
        let name = ctx.doc.get(id).map_or("", |n| n.name());
        format!("{name} ({why})")
    };
    let mut unfixed: Vec<String> = measured
        .skipped
        .iter()
        .map(|(id, why)| named_as(*id, why))
        .collect();
    unfixed.extend(
        nodes
            .iter()
            .filter(|id| {
                !measured.findings.iter().any(|f| f.id == **id)
                    && !measured.skipped.iter().any(|(s, _)| s == *id)
            })
            .map(|id| named_as(*id, "not a shown text layer or small shape")),
    );
    let mut ops = Vec::new();
    let mut fixed: Vec<String> = Vec::new();
    for f in measured.findings.iter().filter(|f| !f.passes()) {
        let name = ctx.doc.get(f.id).map_or("", |n| n.name()).to_owned();
        let new_fill = ctx.ids.mint_item();
        let made =
            |fix: Fix| crate::contrast::fix_transaction(ctx.doc, f.id, f, level, fix, new_fill);
        let (tx, after) = match named {
            Some(fix) => match made(fix) {
                Some(tx) => (tx, None),
                // Out of its scope, or a bound fill the runs would lose.
                None if matches!(fix, Fix::Var(_)) => {
                    unfixed.push(named_as(f.id, "the variable cannot be bound there"));
                    continue;
                }
                None => continue,
            },
            // A sample is the worst pixel for the ink measured, so a new ink is
            // measured again: on a busy ground its own worst pixel is elsewhere,
            // and that sample joins the ones it must pass.
            None => {
                let mut must = f.clone();
                let mut landed = None;
                for _ in 0..FIX_TRIES {
                    let Some(c) = must
                        .worst()
                        .and_then(|w| crate::contrast::nearest(&must, level, w.ink))
                    else {
                        break;
                    };
                    let Some(tx) = made(Fix::Colour(c)) else {
                        break;
                    };
                    let mut scratch = ctx.doc.clone();
                    if scratch.apply(&tx).is_err() {
                        break;
                    }
                    let again = probe.measure(&scratch, &[f.id], level);
                    match again.findings.into_iter().find(|g| g.id == f.id) {
                        Some(g) if !g.passes() => must.samples.extend(g.samples),
                        g => {
                            landed = Some((tx, c, g.map(|g| g.ratio)));
                            break;
                        }
                    }
                }
                match landed {
                    Some((tx, c, ratio)) => (tx, Some((c, ratio))),
                    None => {
                        unfixed.push(named_as(
                            f.id,
                            "no colour at its hue passes over all of its ground; a calmer or darker ground behind it would",
                        ));
                        continue;
                    }
                }
            }
        };
        ops.extend(tx.0);
        if let Some((c, ratio)) = after {
            let hex = crate::words::nearest_hex_of(c).unwrap_or_default();
            fixed.push(match ratio {
                Some(r) => format!("{name} to {hex}, {}", level.format(r)),
                None => format!("{name} to {hex}"),
            });
        }
    }
    let mut said: Vec<String> = Vec::new();
    if !fixed.is_empty() {
        said.push(format!("Set {}", fixed.join("; ")));
    }
    // Nothing changed is "they pass" only when every layer was measured.
    if !unfixed.is_empty() {
        let why = format!("could not fix {}", unfixed.join(", "));
        if ops.is_empty() {
            return Err(a.invalid("nodes", why));
        }
        said.push(why);
    }
    let done = Done::ops(ops);
    Ok(match said.is_empty() {
        true => done,
        false => done.saying(said.join(". ")),
    })
}

/// How many inks `fix_contrast` tries on one layer, each measured over its own
/// worst pixel, before it says no colour at the hue passes.
const FIX_TRIES: usize = 6;
