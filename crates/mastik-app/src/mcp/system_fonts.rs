//! The installed font families `serve` lists and draws with, and the faces a
//! thread with no font service (`serve`, the cover renderer) registers. The
//! window has its font service for this; these read the fonts once, on first
//! need, and register a family's faces with the shaping engine when a document
//! names it.

use mastik_core::Document;
use std::collections::HashSet;
use std::path::PathBuf;

pub(crate) struct SystemFonts {
    db: fontdb::Database,
    families: Vec<String>,
    /// The families looked for already, lowercased, found or not: each commit
    /// asks again, and a file read and registered twice is memory kept twice.
    tried: HashSet<String>,
}

impl SystemFonts {
    /// Read every installed face. Slow (a directory walk and a header read per
    /// file), so `serve` calls it once.
    pub(crate) fn load() -> Self {
        Self::load_from(&[], true)
    }

    /// The faces in `dirs`, and the installed ones when `system` says so.
    pub(crate) fn load_from(dirs: &[PathBuf], system: bool) -> Self {
        let mut db = fontdb::Database::new();
        if system {
            db.load_system_fonts();
        }
        for dir in dirs {
            db.load_fonts_dir(dir);
        }
        let families = crate::fonts::listed_families(&db).into_iter().collect();
        Self {
            db,
            families,
            tried: HashSet::new(),
        }
    }

    /// Every installed family, sorted.
    pub(crate) fn families(&self) -> &[String] {
        &self.families
    }

    /// Register the installed faces of each family `doc` names that the engine
    /// on this thread lacks, each family looked for once; whether any
    /// registered, so the caller lays text out again. A family named by one of
    /// a face's other names (a localized one) registers under that name, as
    /// the window's font service does.
    pub(crate) fn register_for(&mut self, doc: &Document) -> bool {
        let mut any = false;
        for (family, _) in mastik_core::families::families_in_use(doc) {
            if mastik_core::text::is_family_available(&family)
                || !self.tried.insert(family.to_lowercase())
            {
                continue;
            }
            let mut read: HashSet<PathBuf> = HashSet::new();
            for face in self.db.faces() {
                let Some(at) = face
                    .families
                    .iter()
                    .position(|(n, _)| n.eq_ignore_ascii_case(&family))
                else {
                    continue;
                };
                let path = match &face.source {
                    fontdb::Source::File(p) | fontdb::Source::SharedFile(p, _) => p.clone(),
                    // The database is filled from files only.
                    fontdb::Source::Binary(_) => continue,
                };
                // A collection file holds several faces; it registers whole once.
                if !read.insert(path.clone()) {
                    continue;
                }
                if let Ok(bytes) = std::fs::read(&path) {
                    // The engine registers a face under its own (English or first)
                    // name; a document naming it otherwise gets it as an alias.
                    any |= match at {
                        0 => {
                            let names = mastik_core::text::register_fonts(bytes.clone());
                            names.iter().any(|n| n.eq_ignore_ascii_case(&family))
                                || mastik_core::text::register_fonts_as(bytes, &family)
                        }
                        _ => mastik_core::text::register_fonts_as(bytes, &family),
                    };
                }
            }
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::{NodeKind, Operation, TextStyle, Transaction};

    /// A document naming an installed face by its other (localized) name gets
    /// it under that name, and asking again reads no file.
    /// flip: `register_for` registering the matched face under its own name
    /// only → fails at "available by the alias".
    #[test]
    #[ignore = "reads the machine's installed fonts"]
    fn system_fonts_register_a_face_by_its_other_name_once() {
        let mut fonts = SystemFonts::load();
        let Some(alias) = fonts
            .db
            .faces()
            .filter(|f| f.families.len() > 1)
            .map(|f| f.families[1].0.clone())
            .find(|n| !mastik_core::text::is_family_available(n))
        else {
            eprintln!("no installed face has a second family name; nothing to check");
            return;
        };
        let mut ids = mastik_core::IdSource::new(0xF0);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let kind = NodeKind::Text {
            content: "Hi".into(),
            style: Box::new(TextStyle {
                font_family: alias.clone(),
                font_size: 24.0,
                ..TextStyle::default()
            }),
            spans: Default::default(),
            para_spans: Default::default(),
            paragraph: Default::default(),
            block: Default::default(),
            sizing: mastik_core::TextSizing::Auto,
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        };
        let id = ids.mint();
        let op = Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind,
            transform: None,
            name: None,
        };
        doc.apply(&Transaction(vec![op])).expect("a text layer");
        assert!(fonts.register_for(&doc), "registered");
        assert!(
            mastik_core::text::is_family_available(&alias),
            "available by the alias {alias}"
        );
        assert!(!fonts.register_for(&doc), "asked once");
    }

    /// `font` with its `name` table replaced by one naming the family `english`
    /// (US English) and `german` (German), its other tables kept.
    fn renamed(font: &[u8], english: &str, german: &str) -> Vec<u8> {
        let be16 = |at: usize| u16::from_be_bytes([font[at], font[at + 1]]);
        let be32 = |at: usize| u32::from_be_bytes(font[at..at + 4].try_into().unwrap());
        let records = [
            (0x0407, 1, german.to_owned()),
            (0x0407, 2, "Regular".to_owned()),
            (0x0409, 1, english.to_owned()),
            (0x0409, 2, "Regular".to_owned()),
            (0x0409, 4, format!("{english} Regular")),
            (0x0409, 6, english.replace(' ', "")),
        ];
        let mut strings = Vec::new();
        let mut name = Vec::new();
        name.extend(0u16.to_be_bytes());
        name.extend((records.len() as u16).to_be_bytes());
        name.extend((6 + 12 * records.len() as u16).to_be_bytes());
        for (lang, id, text) in &records {
            let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for v in [3, 1, *lang, *id, utf16.len() as u16, strings.len() as u16] {
                name.extend(v.to_be_bytes());
            }
            strings.extend(utf16);
        }
        name.extend(strings);

        let count = usize::from(be16(4));
        let tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
            .map(|i| {
                let rec = 12 + 16 * i;
                let tag: [u8; 4] = font[rec..rec + 4].try_into().unwrap();
                let (at, len) = (be32(rec + 8) as usize, be32(rec + 12) as usize);
                let data = if &tag == b"name" {
                    name.clone()
                } else {
                    font[at..at + len].to_vec()
                };
                (tag, data)
            })
            .collect();
        let mut out = font[..12].to_vec();
        let mut body = Vec::new();
        let start = 12 + 16 * count;
        for (tag, data) in &tables {
            out.extend(tag);
            out.extend(0u32.to_be_bytes());
            out.extend(((start + body.len()) as u32).to_be_bytes());
            out.extend((data.len() as u32).to_be_bytes());
            body.extend(data);
            body.resize(body.len().next_multiple_of(4), 0);
        }
        out.extend(body);
        out
    }

    /// The same rule on a fixture face, so it runs everywhere: a family named by
    /// a face's second (German) name registers under it, and a second ask
    /// registers nothing.
    /// flip: registering the matched face under its own name only → fails at
    /// "available by the alias". Removing the `tried` insert fails only at
    /// "remembered": once the alias is registered the availability check skips
    /// the family before `tried` is read, so the re-read it saves is unseen here.
    #[test]
    fn a_fixture_face_registers_by_its_other_name_once() {
        let (english, german) = ("Mastik Fixture Probe", "Mastik Vorlage Probe");
        let dir = std::env::temp_dir().join(format!(
            "mastik-system-fonts-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let icons = include_bytes!("../../assets/fonts/MastikIcons.ttf");
        std::fs::write(dir.join("probe.ttf"), renamed(icons, english, german)).unwrap();
        let mut fonts = SystemFonts::load_from(std::slice::from_ref(&dir), false);
        let names: Vec<&str> = fonts
            .db
            .faces()
            .flat_map(|f| f.families.iter().map(|(n, _)| n.as_str()))
            .collect();
        assert!(
            names.contains(&german) && names.contains(&english),
            "fixture: the face carries both names, got {names:?}"
        );
        assert!(
            !mastik_core::text::is_family_available(german),
            "fixture: the alias is not registered yet"
        );

        let mut ids = mastik_core::IdSource::new(0xF1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let op = Operation::CreateNode {
            id: ids.mint(),
            parent: root,
            index: 0,
            kind: NodeKind::Text {
                content: "Hi".into(),
                style: Box::new(TextStyle {
                    font_family: german.into(),
                    font_size: 24.0,
                    ..TextStyle::default()
                }),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        };
        doc.apply(&Transaction(vec![op])).expect("a text layer");
        assert!(fonts.register_for(&doc), "registered");
        assert!(
            mastik_core::text::is_family_available(german),
            "available by the alias {german}"
        );
        assert!(!fonts.register_for(&doc), "asked once");
        assert!(
            fonts.tried.contains(&german.to_lowercase()),
            "and remembered"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
