//! `mastik diff` and `mastik merge` — two documents compared, or three merged,
//! as git's diff and merge drivers use them.

use crate::{Command, DIFF_USAGE, MERGE_USAGE, atomic};

pub(crate) fn parse_diff(args: &[String]) -> Result<Command, String> {
    const USAGE: &str = DIFF_USAGE;
    let mut files = Vec::new();
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            other if other.starts_with('-') => {
                return Err(format!("unknown option {other}\n{USAGE}"));
            }
            other => files.push(other.to_string()),
        }
    }
    match <[String; 2]>::try_from(files) {
        Ok([a, b]) => Ok(Command::Diff { a, b, json }),
        Err(files) => Err(format!(
            "diff takes two documents; got {}\n{USAGE}",
            files.len()
        )),
    }
}

pub(crate) fn parse_merge(args: &[String]) -> Result<Command, String> {
    const USAGE: &str = MERGE_USAGE;
    let (mut files, mut out) = (Vec::new(), None);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => {
                i += 1;
                let value = args.get(i).filter(|v| !v.starts_with('-'));
                out = Some(
                    value
                        .ok_or_else(|| format!("-o wants a filename\n{USAGE}"))?
                        .clone(),
                );
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option {other}\n{USAGE}"));
            }
            other => files.push(other.to_string()),
        }
        i += 1;
    }
    match <[String; 3]>::try_from(files) {
        Ok([base, ours, theirs]) => Ok(Command::Merge {
            base,
            ours,
            theirs,
            out,
        }),
        Err(files) => Err(format!(
            "merge takes three documents; got {}\n{USAGE}",
            files.len()
        )),
    }
}

/// `mastik merge`: whether it merged cleanly, after writing the result and listing
/// each conflict on stderr.
pub(crate) fn run_merge(
    base: &str,
    ours: &str,
    theirs: &str,
    out: Option<&str>,
) -> Result<bool, String> {
    let read = |file: &str| std::fs::read(file).map_err(|e| format!("cannot read {file}: {e}"));
    let merged = mastik_core::merge::merge(&read(base)?, &read(ours)?, &read(theirs)?)
        .map_err(|e| format!("cannot merge: {e}"))?;
    let out = out.unwrap_or(ours);
    // Atomic: the default target is `ours` itself, the only copy of that side.
    atomic::write(std::path::Path::new(out), &merged.bytes)
        .map_err(|e| format!("cannot write {out}: {e}"))?;
    for c in &merged.conflicts {
        eprintln!("conflict: {c}");
    }
    Ok(merged.conflicts.is_empty())
}

/// `mastik diff`'s output and whether the documents differ. The text says nothing
/// when they do not, as `diff` does; the JSON is written either way.
pub(crate) fn diff_files(a: &str, b: &str, json: bool) -> Result<(String, bool), String> {
    let load = |file: &str| {
        let bytes = std::fs::read(file).map_err(|e| format!("cannot read {file}: {e}"))?;
        mastik_core::io::load(&bytes).map_err(|e| format!("cannot load {file}: {e}"))
    };
    let d = mastik_core::diff::diff(&load(a)?, &load(b)?);
    let report = if json {
        serde_json::to_string_pretty(&d).map_err(|e| format!("cannot serialize the diff: {e}"))?
            + "\n"
    } else {
        d.text()
    };
    Ok((report, !d.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    /// `diff` takes exactly two documents and one flag, and refuses the rest.
    #[test]
    fn diff_takes_two_documents_and_json() {
        let diff = |s: &[&str]| {
            let mut v = vec!["diff".to_string()];
            v.extend(s.iter().map(|a| a.to_string()));
            parse(&v)
        };
        assert_eq!(
            diff(&["a.mastik", "--json", "b.mastik"]),
            Ok(Command::Diff {
                a: "a.mastik".into(),
                b: "b.mastik".into(),
                json: true,
            })
        );
        for refused in [
            &["a.mastik"][..],
            &["a.mastik", "b.mastik", "c.mastik"],
            &["a.mastik", "b.mastik", "--svg"],
        ] {
            assert!(diff(refused).is_err(), "{refused:?}");
        }
    }

    /// `merge` takes three documents and an output, and refuses the rest.
    #[test]
    fn merge_takes_three_documents_and_an_output() {
        let merge = |s: &[&str]| {
            let mut v = vec!["merge".to_string()];
            v.extend(s.iter().map(|a| a.to_string()));
            parse(&v)
        };
        assert_eq!(
            merge(&["o", "a", "b", "-o", "m"]),
            Ok(Command::Merge {
                base: "o".into(),
                ours: "a".into(),
                theirs: "b".into(),
                out: Some("m".into()),
            })
        );
        for refused in [
            &["o", "a"][..],
            &["o", "a", "b", "c"],
            &["o", "a", "b", "--x"],
        ] {
            assert!(merge(refused).is_err(), "{refused:?}");
        }
    }

    /// `run_merge` writes over ours by default, as git's driver protocol has it,
    /// and answers whether the merge was clean.
    #[test]
    fn run_merge_writes_over_ours_and_answers_clean() {
        use mastik_core::{IdSource, NodeKind, Operation, Transaction};
        let dir = std::env::temp_dir().join(format!("mastik-merge-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut ids = IdSource::new(0xD4);
        let root = ids.mint();
        let dot = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: dot,
            parent: root,
            index: 0,
            kind: NodeKind::Ellipse {
                size: mastik_core::kurbo::Size::new(10.0, 10.0),
                arc: mastik_core::EllipseArc::default(),
            },
            transform: None,
            name: Some("Dot".into()),
        }]))
        .unwrap();
        let named = |name: &str| {
            let mut d = doc.clone();
            d.apply(&Transaction(vec![Operation::SetName {
                id: dot,
                name: name.into(),
            }]))
            .unwrap();
            mastik_core::io::save(&d).unwrap()
        };
        let write = |file: &str, bytes: &[u8]| {
            let p = dir.join(file);
            std::fs::write(&p, bytes).unwrap();
            p.to_string_lossy().into_owned()
        };
        let base = write("o.mastik", &mastik_core::io::save(&doc).unwrap());
        let ours = write("a.mastik", &named("Ours"));
        let theirs = write("b.mastik", &mastik_core::io::save(&doc).unwrap());
        assert_eq!(run_merge(&base, &ours, &theirs, None), Ok(true));
        assert_eq!(std::fs::read(&ours).unwrap(), named("Ours"));

        let theirs = write("b.mastik", &named("Theirs"));
        assert_eq!(run_merge(&base, &ours, &theirs, None), Ok(false));
        assert!(run_merge(&base, "missing.mastik", &theirs, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two saves of one document differ in nothing and print nothing; an edit
    /// differs and names the layer; a missing file is an error, not a difference.
    #[test]
    fn diff_files_answers_whether_two_documents_differ() {
        use mastik_core::{IdSource, NodeKind, Operation, Transaction};
        let dir = std::env::temp_dir().join(format!("mastik-diff-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut ids = IdSource::new(0xD2);
        let root = ids.mint();
        let rect = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Ellipse {
                size: mastik_core::kurbo::Size::new(10.0, 10.0),
                arc: mastik_core::EllipseArc::default(),
            },
            transform: None,
            name: Some("Dot".into()),
        }]))
        .unwrap();
        let a = dir.join("a.mastik");
        std::fs::write(&a, mastik_core::io::save(&doc).unwrap()).unwrap();
        doc.apply(&Transaction(vec![Operation::SetName {
            id: rect,
            name: "Spot".into(),
        }]))
        .unwrap();
        let b = dir.join("b.mastik");
        std::fs::write(&b, mastik_core::io::save(&doc).unwrap()).unwrap();
        let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());

        assert_eq!(diff_files(a, a, false), Ok((String::new(), false)));
        let (text, differs) = diff_files(a, b, false).unwrap();
        assert!(differs);
        assert!(
            text.contains("~ Spot") && text.contains("name: “Dot” → “Spot”"),
            "{text}"
        );
        let (json, _) = diff_files(a, b, true).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["pages"][0]["layers"][0]["status"], "changed");
        let missing = dir.join("missing.mastik");
        assert!(diff_files(a, missing.to_str().unwrap(), false).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
