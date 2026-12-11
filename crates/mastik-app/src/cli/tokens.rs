//! `mastik tokens` — a document's variables and styles out as DTCG `tokens.json`,
//! or a `tokens.json` applied to a document once.

use super::args::Args;
use super::load_document;
use crate::infra::atomic;
use crate::infra::fs::same_file;
use crate::{Command, data, session, tokens_import};

/// What `mastik tokens` takes, for its refusals and `help tokens`.
pub(crate) const TOKENS_USAGE: &str = "usage: mastik tokens export <file.mastik> [--mode <name>] [-o <tokens.json>]\n       \
     mastik tokens import <file.mastik> <tokens.json> [--collection <name>] [--removals] \
     [-o <out.mastik>]";

pub(crate) fn parse_tokens(args: &[String]) -> Result<Command, String> {
    const USAGE: &str = TOKENS_USAGE;
    match args.first().map(String::as_str) {
        Some("export") => {}
        Some("import") => return parse_tokens_import(&args[1..], USAGE),
        _ => return Err(USAGE.to_string()),
    }
    let (mut file, mut mode, mut out) = (None, None, None);
    let mut a = Args::new(&args[1..], USAGE);
    while let Some(arg) = a.next() {
        match arg {
            flag @ ("--mode" | "-o" | "--out") => {
                let value = a.value(flag)?;
                match flag {
                    "--mode" => mode = Some(value),
                    _ => out = Some(value),
                }
            }
            other if other.starts_with('-') => return Err(a.unknown(other)),
            other if file.is_some() => {
                return Err(format!(
                    "tokens export takes one document; got a second, {other}\n{USAGE}"
                ));
            }
            other => file = Some(other.to_string()),
        }
    }
    Ok(Command::TokensExport {
        file: file.ok_or_else(|| USAGE.to_string())?,
        mode,
        out,
    })
}

/// `mastik tokens import`'s arguments, after `import`.
fn parse_tokens_import(args: &[String], usage: &str) -> Result<Command, String> {
    let (mut files, mut collection, mut removals, mut out) = (Vec::new(), None, false, None);
    let mut a = Args::new(args, usage);
    while let Some(arg) = a.next() {
        match arg {
            "--removals" => removals = true,
            flag @ ("--collection" | "-o" | "--out") => {
                let value = a.value(flag)?;
                match flag {
                    "--collection" => collection = Some(value),
                    _ => out = Some(value),
                }
            }
            other if other.starts_with('-') => return Err(a.unknown(other)),
            other => files.push(other.to_string()),
        }
    }
    match <[String; 2]>::try_from(files) {
        Ok([file, tokens]) => Ok(Command::TokensImport {
            file,
            tokens,
            collection,
            removals,
            out,
        }),
        Err(files) => Err(format!(
            "tokens import takes a document and a tokens file; got {} of them\n{usage}",
            files.len()
        )),
    }
}

/// `mastik tokens import`: the rows applied through an editor session, so they
/// settle as the review's *Import* does, and the document written atomically,
/// over itself unless `out` names another file. Nothing is written over the
/// document when nothing changes; another `out` still gets the document as it
/// stands. An `out` naming the tokens file is refused. Answers the line to
/// print; what is left out goes to stderr.
pub(crate) fn run_tokens_import(
    file: &str,
    tokens: &str,
    collection: Option<&str>,
    removals: bool,
    out: Option<&str>,
) -> Result<String, String> {
    let path = std::path::Path::new;
    let target = out.unwrap_or(file);
    if same_file(path(target), path(tokens)) {
        return Err(format!(
            "refusing to write the document over {tokens}, the tokens file it reads"
        ));
    }
    let bytes = std::fs::read(file).map_err(|e| format!("cannot read {file}: {e}"))?;
    let doc = mastik_core::io::load(&bytes).map_err(|e| format!("cannot load {file}: {e}"))?;
    let text = std::fs::read(tokens)
        .map_err(|e| e.to_string())
        .and_then(data::link::tokens_text)
        .map_err(|e| format!("cannot read {tokens}: {e}"))?;
    let mut s = session::EditorSession::new();
    s.adopt_document(doc, None);
    let one = tokens_import::one_shot(&s.doc, &mut s.ids, &text, collection, removals)?;
    for l in &one.left_out {
        eprintln!("left out: {} ({})", l.path, l.ty);
    }
    if one.kit > 0 {
        eprintln!(
            "{} {} to a kit, left as the kit has it",
            one.kit,
            if one.kit == 1 {
                "token belongs"
            } else {
                "tokens belong"
            }
        );
    }
    let counts = format!(
        "{} added, {} changed, {} renamed, {} removed",
        one.added, one.changed, one.renamed, one.removed
    );
    if one.ops.is_empty() {
        // The document already holds the result; another `-o` is still this
        // command's output, so it must not be left missing or stale.
        if out.is_none() || same_file(path(target), path(file)) {
            return Ok(format!("nothing to change in {file}"));
        }
        atomic::write(path(target), &bytes).map_err(|e| format!("cannot write {target}: {e}"))?;
        return Ok(format!("nothing to change in {file}; wrote {target}"));
    }
    s.try_commit(mastik_core::Transaction(one.ops))
        .map_err(|e| format!("cannot apply {tokens}: {e:?}"))?;
    let saved = mastik_core::io::save_checked(&s.doc).map_err(|e| format!("cannot save: {e}"))?;
    // Atomic: the default target is the document itself.
    atomic::write(path(target), &saved).map_err(|e| format!("cannot write {target}: {e}"))?;
    Ok(format!("{counts}; wrote {target}"))
}

/// `mastik tokens export`: the DTCG file to `out`, or to stdout, its notes on
/// stderr. `mode` names the mode in every collection that has one of that name;
/// one the document does not have is refused with the names it does, and an
/// `out` naming the document.
pub(crate) fn run_tokens_export(
    file: &str,
    mode: Option<&str>,
    out: Option<&str>,
) -> Result<(), String> {
    if let Some(path) = out
        && same_file(std::path::Path::new(path), std::path::Path::new(file))
    {
        return Err(format!(
            "refusing to write the tokens over {file}, the document they are read from"
        ));
    }
    let doc = load_document(file)?;
    let modes: Vec<&mastik_core::Mode> = doc.variables().modes().collect();
    let chosen: Vec<mastik_core::ModeId> = match mode {
        None => Vec::new(),
        Some(name) => {
            let named: Vec<_> = modes
                .iter()
                .filter(|m| m.name == name)
                .map(|m| m.id)
                .collect();
            if named.is_empty() {
                let mut names: Vec<&str> = Vec::new();
                for m in &modes {
                    if !names.contains(&m.name.as_str()) {
                        names.push(&m.name);
                    }
                }
                return Err(format!(
                    "{file} has no mode {name:?}; its modes: {}",
                    names.join(", ")
                ));
            }
            named
        }
    };
    let tokens = mastik_export::dtcg::tokens_in(&doc, &chosen);
    for note in &tokens.notes {
        eprintln!("note: {note}");
    }
    match out {
        Some(path) => {
            std::fs::write(path, &tokens.json).map_err(|e| format!("cannot write {path}: {e}"))
        }
        None => {
            print!("{}", tokens.json);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    /// `tokens import` takes a document, a tokens file, a collection, removals and
    /// an output, and refuses the rest.
    #[test]
    fn tokens_import_takes_a_document_and_a_tokens_file() {
        let tokens = |s: &[&str]| {
            let mut v = vec!["tokens".to_string(), "import".to_string()];
            v.extend(s.iter().map(|a| a.to_string()));
            parse(&v)
        };
        assert_eq!(
            tokens(&[
                "a.mastik",
                "t.json",
                "--removals",
                "--collection",
                "Brand",
                "-o",
                "b.mastik"
            ]),
            Ok(Command::TokensImport {
                file: "a.mastik".into(),
                tokens: "t.json".into(),
                collection: Some("Brand".into()),
                removals: true,
                out: Some("b.mastik".into()),
            })
        );
        for refused in [
            &["a.mastik"][..],
            &["a.mastik", "t.json", "u.json"],
            &["a.mastik", "t.json", "--collection"],
            &["a.mastik", "t.json", "--mode", "Dark"],
        ] {
            assert!(tokens(refused).is_err(), "{refused:?}");
        }
    }

    /// An import adds the file's tokens, changes a value it moved, keeps what it
    /// dropped unless `--removals` asks, writes nothing when nothing changes, and
    /// leaves the document alone under `-o`.
    ///
    /// flip: `one_shot` ticking removals whatever is asked → fails at the first
    /// red import's count, `1 removed`.
    #[test]
    fn tokens_import_applies_the_file_once() {
        let dir = std::env::temp_dir().join(format!("mastik-tokens-in-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let doc = dir.join("a.mastik");
        let blank = mastik_core::io::save(&mastik_core::Document::new(
            mastik_core::IdSource::new(0xD6).mint(),
        ))
        .unwrap();
        std::fs::write(&doc, &blank).unwrap();
        let doc = doc.to_string_lossy().into_owned();
        let write = |name: &str, text: &str| {
            let p = dir.join(name);
            std::fs::write(&p, text).unwrap();
            p.to_string_lossy().into_owned()
        };
        let both = write(
            "both.json",
            r##"{"brand": {"$type": "color", "$value": "#3366cc"},
                "sm": {"$type": "dimension", "$value": "8px"}}"##,
        );
        let red = write(
            "red.json",
            r##"{"brand": {"$type": "color", "$value": "#ff0000"}}"##,
        );
        let names = || -> Vec<String> {
            let d = mastik_core::io::load(&std::fs::read(&doc).unwrap()).unwrap();
            let mut n: Vec<String> = d.variables().iter().map(|v| v.name.clone()).collect();
            n.sort();
            n
        };

        let copy = dir.join("b.mastik").to_string_lossy().into_owned();
        run_tokens_import(&doc, &both, None, false, Some(&copy)).unwrap();
        assert_eq!(
            std::fs::read(&doc).unwrap(),
            blank,
            "-o leaves the document"
        );

        let line = run_tokens_import(&doc, &both, None, false, None).unwrap();
        assert!(line.contains(" 0 changed"), "{line}");
        assert_eq!(names(), ["brand", "sm"]);
        let applied = std::fs::read(&doc).unwrap();
        let line = run_tokens_import(&doc, &both, None, false, None).unwrap();
        assert!(line.starts_with("nothing to change"), "{line}");
        assert_eq!(std::fs::read(&doc).unwrap(), applied, "nothing written");

        let line = run_tokens_import(&doc, &red, None, false, None).unwrap();
        assert!(
            line.starts_with("0 added, 1 changed, 0 renamed, 0 removed"),
            "{line}"
        );
        assert_eq!(names(), ["brand", "sm"], "kept without --removals");
        let line = run_tokens_import(&doc, &red, None, true, None).unwrap();
        assert!(line.contains(" 1 removed"), "{line}");
        assert_eq!(names(), ["brand"]);

        assert!(run_tokens_import(&doc, &red, Some("Nope"), false, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An `-o` naming the tokens file is refused and leaves it; an `-o` naming
    /// another file is written even when nothing changes, so it is never left
    /// missing.
    ///
    /// flip: `run_tokens_import` without its tokens-file check → fails at
    /// `unwrap_err`; returning before the write whenever nothing changes →
    /// fails at "wrote".
    #[test]
    fn tokens_import_guards_and_always_writes_its_output() {
        let dir = std::env::temp_dir().join(format!("mastik-tokens-out-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let doc = dir.join("a.mastik");
        let blank = mastik_core::io::save(&mastik_core::Document::new(
            mastik_core::IdSource::new(0xD7).mint(),
        ))
        .unwrap();
        std::fs::write(&doc, &blank).unwrap();
        let doc = doc.to_string_lossy().into_owned();
        let tokens = dir.join("t.json");
        let text = r##"{"brand": {"$type": "color", "$value": "#3366cc"}}"##;
        std::fs::write(&tokens, text).unwrap();
        let tokens = tokens.to_string_lossy().into_owned();

        let err = run_tokens_import(&doc, &tokens, None, false, Some(&tokens)).unwrap_err();
        assert!(err.contains("refusing"), "{err}");
        assert_eq!(std::fs::read_to_string(&tokens).unwrap(), text);

        run_tokens_import(&doc, &tokens, None, false, None).unwrap();
        let applied = std::fs::read(&doc).unwrap();
        let out = dir.join("build.mastik").to_string_lossy().into_owned();
        let line = run_tokens_import(&doc, &tokens, None, false, Some(&out)).unwrap();
        assert!(line.starts_with("nothing to change"), "{line}");
        assert!(line.ends_with(&format!("wrote {out}")), "{line}");
        assert_eq!(std::fs::read(&out).unwrap(), applied);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A tokens file Windows PowerShell 5.1's `>` wrote, UTF-16 with its mark,
    /// imports as its text does.
    ///
    /// flip: `run_tokens_import` reading with `read_to_string` → fails at the
    /// `unwrap` of the import.
    #[test]
    fn tokens_import_reads_a_utf16_file() {
        let dir = std::env::temp_dir().join(format!("mastik-tokens-u16-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let doc = dir.join("a.mastik");
        let blank = mastik_core::io::save(&mastik_core::Document::new(
            mastik_core::IdSource::new(0xD8).mint(),
        ))
        .unwrap();
        std::fs::write(&doc, &blank).unwrap();
        let doc = doc.to_string_lossy().into_owned();
        let text = r##"{"brand": {"$type": "color", "$value": "#3366cc"}}"##;
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let tokens = dir.join("t.json");
        std::fs::write(&tokens, &bytes).unwrap();
        let tokens = tokens.to_string_lossy().into_owned();
        let line = run_tokens_import(&doc, &tokens, None, false, None).unwrap();
        assert!(!line.starts_with("0 added"), "{line}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An export `-o` naming the document it reads is refused and leaves it.
    ///
    /// flip: `run_tokens_export` without its document check → fails at
    /// `unwrap_err`.
    #[test]
    fn tokens_export_refuses_to_write_over_its_document() {
        let dir = std::env::temp_dir().join(format!("mastik-tokens-ex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let doc = dir.join("a.mastik");
        let blank = mastik_core::io::save(&mastik_core::Document::new(
            mastik_core::IdSource::new(0xD9).mint(),
        ))
        .unwrap();
        std::fs::write(&doc, &blank).unwrap();
        let doc = doc.to_string_lossy().into_owned();
        let err = run_tokens_export(&doc, None, Some(&doc)).unwrap_err();
        assert!(err.contains("refusing"), "{err}");
        assert_eq!(std::fs::read(&doc).unwrap(), blank, "the document stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `tokens export` takes one document, a mode and an output, and refuses the rest.
    #[test]
    fn tokens_export_takes_one_document_a_mode_and_an_output() {
        let tokens = |s: &[&str]| {
            let mut v = vec!["tokens".to_string()];
            v.extend(s.iter().map(|a| a.to_string()));
            parse(&v)
        };
        assert_eq!(
            tokens(&["export", "a.mastik", "--mode", "Dark", "-o", "t.json"]),
            Ok(Command::TokensExport {
                file: "a.mastik".into(),
                mode: Some("Dark".into()),
                out: Some("t.json".into()),
            })
        );
        for refused in [
            &["a.mastik"][..],
            &["export"],
            &["export", "a.mastik", "b.mastik"],
            &["export", "a.mastik", "--mode"],
            &["export", "a.mastik", "-o", "--mode"],
            &["export", "a.mastik", "--svg"],
        ] {
            assert!(tokens(refused).is_err(), "{refused:?}");
        }
    }

    /// The CLI writes the file `mastik_export::dtcg` makes, a mode's name read in
    /// every collection that has it, and refuses a mode the document does not
    /// have, naming the ones it does.
    /// flip: `run_tokens_export` taking the first mode of the name → fails at
    /// "every collection's Dark".
    #[test]
    fn tokens_export_writes_the_file_and_refuses_an_unknown_mode() {
        use mastik_core::{Cell, IdSource, Mode, Operation, Transaction, VarKind, Variable};
        let dir = std::env::temp_dir().join(format!("mastik-tokens-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut ids = IdSource::new(0xD3);
        let mut doc = mastik_core::Document::new(ids.mint());
        let (m, dark, v) = (ids.mint_mode(), ids.mint_mode(), ids.mint_var());
        doc.apply(&Transaction(vec![
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: m,
                    name: "Light".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: dark,
                    name: "Dark".into(),
                },
                index: 1,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: v,
                    name: "space/4".into(),
                    kind: VarKind::Number,
                    cells: [(m, Cell::Number(4.0)), (dark, Cell::Number(8.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ]))
        .unwrap();
        // A second collection with modes of the same names.
        let (surface, s_light, s_dark, w) = (
            ids.mint_collection(),
            ids.mint_mode(),
            ids.mint_mode(),
            ids.mint_var(),
        );
        doc.apply(&Transaction(vec![
            Operation::AddCollection {
                collection: mastik_core::variable::Collection {
                    id: surface,
                    name: "Surface".into(),
                    modes: vec![
                        Mode {
                            id: s_light,
                            name: "Light".into(),
                        },
                        Mode {
                            id: s_dark,
                            name: "Dark".into(),
                        },
                    ],
                    breakpoints: None,
                },
                index: 1,
            },
            Operation::AddVariable {
                var: Variable {
                    id: w,
                    name: "radius/card".into(),
                    kind: VarKind::Number,
                    cells: [(s_light, Cell::Number(2.0)), (s_dark, Cell::Number(6.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ]))
        .unwrap();
        let src = dir.join("a.mastik");
        std::fs::write(&src, mastik_core::io::save(&doc).unwrap()).unwrap();
        let out = dir.join("t.json");
        let (src, out) = (src.to_str().unwrap(), out.to_str().unwrap());

        run_tokens_export(src, Some("Dark"), Some(out)).unwrap();
        let written = std::fs::read_to_string(out).unwrap();
        assert_eq!(
            written,
            mastik_export::dtcg::tokens_in(&doc, &[dark, s_dark]).json,
            "every collection's Dark"
        );
        assert_ne!(
            written,
            mastik_export::dtcg::tokens(&doc, Some(dark)).json,
            "fixture: the second collection's Dark differs from its default"
        );
        assert_ne!(
            written,
            mastik_export::dtcg::tokens(&doc, None).json,
            "--mode is read"
        );
        let err = run_tokens_export(src, Some("Dusk"), Some(out)).unwrap_err();
        assert!(err.contains("Dusk") && err.contains("Light"), "{err}");
        assert_eq!(err.matches("Light").count(), 1, "each name once: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
