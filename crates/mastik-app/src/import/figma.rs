//! Figma's REST client: a file and its pictures fetched by key with a personal
//! token, and the fetched files read into a document in the reading child.

use super::foreign::{Pictures, Read, SourceRow};

/// Where Figma's REST API lives.
const FIGMA_API: &str = "https://api.figma.com/v1";
/// The most a fetched file and its pictures may weigh together.
const FIGMA_LIMIT: u64 = 2 << 30;
/// The most `file.json` alone may weigh: the reader parses it whole into a
/// JSON value, some twenty times its bytes, as `foreign::JSON_ENTRY_LIMIT`
/// bounds another tool's entry for the same reason.
const FIGMA_JSON_LIMIT: u64 = 128 << 20;

/// A fetched Figma file and its pictures, for `mastik_core::figma_in`.
struct Fetched(std::collections::BTreeMap<String, Vec<u8>>);

impl mastik_core::foreign::Archive for Fetched {
    fn entry(&mut self, name: &str) -> Option<Vec<u8>> {
        self.0.get(name).cloned()
    }
}

/// Fetch the file at `key` with `token`, on the worker: the file with its
/// geometry, then the address of each picture it fills with, then the pictures,
/// with how many bytes came. The token goes to Figma and nowhere else.
pub(crate) fn fetch_figma(
    key: &str,
    token: &str,
) -> Result<(std::collections::BTreeMap<String, Vec<u8>>, u64), String> {
    // No test reaches Figma: the plan is tested through `fetch_with`, the read
    // through `read_figma`.
    if cfg!(test) {
        return Err("A test build does not reach Figma".into());
    }
    let agent = crate::infra::net::agent(crate::infra::net::Deadlines::LONG, false);
    fetch_with(key, &mut transport(&agent, token))
}

/// [`Get`] over the network: `token` sent only where a request asks for it.
/// A status is read here, since a 429's `Retry-After` says how long to wait.
fn transport<'a>(
    agent: &'a ureq::Agent,
    token: &'a str,
) -> impl FnMut(&str, bool, u64) -> Result<Vec<u8>, Got> + 'a {
    move |url, with_token, max| {
        let mut req = agent.get(url);
        if with_token {
            req = req.header("X-Figma-Token", token);
        }
        let mut resp = req.call().map_err(|e| Got::Failed(fetch_failed(e)))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let wait = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse().ok());
            return Err(Got::Failed(status_failed(status, wait)));
        }
        let declared = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        if declared.is_some_and(|n| n > max) {
            return Err(Got::TooLarge);
        }
        // `read_capped` says so when the answer passes `max`, as it arrives.
        crate::infra::net::read_capped(resp.body_mut(), max).map_err(|e| {
            match e.to_string().starts_with("the answer is larger than") {
                true => Got::TooLarge,
                false => Got::Failed(format!("Figma's answer did not arrive whole: {e}")),
            }
        })
    }
}

/// Why one request of a fetch brought nothing: its answer passed the bytes it
/// was allowed, or it failed, with what to say.
enum Got {
    TooLarge,
    Failed(String),
}

/// One request: its URL, whether it carries the token, and the most bytes its
/// answer may hold.
type Get<'a> = dyn FnMut(&str, bool, u64) -> Result<Vec<u8>, Got> + 'a;

/// [`fetch_figma`]'s plan, apart from the transport: `get` fetches a URL, with
/// the token or without, refusing an answer past the bytes it is given. The
/// file is capped at [`FIGMA_JSON_LIMIT`] and everything at [`FIGMA_LIMIT`]
/// together; the picture addresses and each picture may fail without failing
/// the fetch.
fn fetch_with(
    key: &str,
    get: &mut Get<'_>,
) -> Result<(std::collections::BTreeMap<String, Vec<u8>>, u64), String> {
    let mut used = 0u64;
    let mut fetch = |url: &str, with_token: bool, cap: u64| -> Result<Vec<u8>, Got> {
        let bytes = get(url, with_token, cap.min(FIGMA_LIMIT.saturating_sub(used)))?;
        used += bytes.len() as u64;
        Ok(bytes)
    };
    let mut files = std::collections::BTreeMap::new();
    let file = match fetch(
        &format!("{FIGMA_API}/files/{key}?geometry=paths"),
        true,
        FIGMA_JSON_LIMIT,
    ) {
        Ok(bytes) => bytes,
        Err(Got::TooLarge) => {
            return Err(format!(
                "Figma's file is larger than the {} MB Mastik reads",
                FIGMA_JSON_LIMIT >> 20
            ));
        }
        Err(Got::Failed(why)) => return Err(why),
    };
    files.insert("file.json".to_owned(), file);
    // Without the addresses the file still comes in, its pictures reported missing.
    let addresses: serde_json::Value =
        fetch(&format!("{FIGMA_API}/files/{key}/images"), true, u64::MAX)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
    if let Some(images) = addresses
        .get("meta")
        .and_then(|m| m.get("images"))
        .and_then(|i| i.as_object())
    {
        for (reference, url) in images {
            // Pictures are served from storage that wants no token, and one that
            // does not arrive is reported by the reader, not fatal here.
            if let Some(url) = url.as_str()
                && let Ok(bytes) = fetch(url, false, u64::MAX)
            {
                files.insert(format!("images/{reference}"), bytes);
            }
        }
    }
    Ok((files, used))
}

/// What a request that got no answer says: Figma not being reached.
fn fetch_failed(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(n) => status_failed(n, None),
        e => format!("Figma could not be reached: {e}"),
    }
}

/// What Figma's answer `status` says, by what it means; a 429 with how long its
/// `Retry-After` (`wait`, in seconds) asks, since a plan's file-read limit can
/// hold for days, and any other status as Figma's error.
fn status_failed(status: u16, wait: Option<u64>) -> String {
    match status {
        401 => "Figma did not accept the token: check it was copied whole".to_owned(),
        403 => "Figma refused the token: it needs read access to file content".to_owned(),
        404 => "Figma has no file at that link that this token can open".to_owned(),
        429 => {
            let wait = match wait {
                None | Some(0..=90) => "a minute".to_owned(),
                Some(s @ 91..=5400) => format!("{} minutes", s.div_ceil(60)),
                Some(s @ 5401..=259_200) => format!("{} hours", s.div_ceil(3600)),
                Some(s) => format!("{} days", s.div_ceil(86_400)),
            };
            format!(
                "Figma's limit on file reads for this account was reached: try Fetch again in {wait}"
            )
        }
        n => format!("Figma answered with an error ({n}): try again later, or a smaller file"),
    }
}

/// `read_figma`'s work, in the reading child.
pub(crate) fn read_figma_here(
    files: std::collections::BTreeMap<String, Vec<u8>>,
) -> Result<Read, String> {
    let actor = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64 | 1);
    let mut ids = mastik_core::IdSource::new(actor);
    let read = mastik_core::figma_in::read(&mut Fetched(files), &mut ids, &mut Pictures)
        .map_err(|e| format!("Could not be read: {e}"))?;
    let report = read.report.into_iter().map(SourceRow::of).collect();
    let name = Some(read.name).filter(|n| !n.trim().is_empty());
    Ok((read.doc, report, read.families.into_iter().collect(), name))
}

#[cfg(test)]
mod tests {
    use super::{FIGMA_JSON_LIMIT, Got, fetch_failed, fetch_with, status_failed};

    /// Each request a fake was asked: its URL, its token, its cap.
    type Asked = std::rc::Rc<std::cell::RefCell<Vec<(String, bool, u64)>>>;

    /// A fake Figma: the file, its picture addresses (`images`, or a failure),
    /// and two pictures, the second failing; every request recorded with
    /// whether it carried the token and the bytes it was allowed.
    fn fake(
        images: Result<&'static str, ()>,
        file_len: usize,
    ) -> (Box<super::Get<'static>>, Asked) {
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = asked.clone();
        let get = move |url: &str, token: bool, max: u64| {
            log.borrow_mut().push((url.to_owned(), token, max));
            let bytes = if url.ends_with("?geometry=paths") {
                // Refused as a transport would, before so much is held.
                if file_len as u64 > max {
                    return Err(Got::TooLarge);
                }
                vec![b' '; file_len]
            } else if url.ends_with("/images") {
                match images {
                    Ok(json) => json.as_bytes().to_vec(),
                    Err(()) => return Err(Got::Failed("403".into())),
                }
            } else if url == "https://s3/a" {
                b"picture".to_vec()
            } else {
                return Err(Got::Failed("expired".into()));
            };
            match bytes.len() as u64 > max {
                true => Err(Got::TooLarge),
                false => Ok(bytes),
            }
        };
        (Box::new(get), asked)
    }

    const ADDRESSES: &str = r#"{"meta":{"images":{"a":"https://s3/a","b":"https://s3/b"}}}"#;

    /// A picture that does not arrive is skipped, not fatal; addresses that
    /// fail still bring the file in; the token goes to Figma's API alone; and
    /// the file itself is capped apart from the rest.
    /// flip: `fetch_with` asking for a picture with the token → fails at "no
    /// token to storage".
    #[test]
    fn a_fetch_keeps_what_arrives_and_sends_the_token_to_figma_alone() {
        let (mut get, asked) = fake(Ok(ADDRESSES), 10);
        let (files, used) = fetch_with("K", &mut get).expect("the file comes in");
        let names: Vec<&str> = files.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            ["file.json", "images/a"],
            "the failed picture is skipped"
        );
        assert_eq!(used, 10 + ADDRESSES.len() as u64 + 7);
        for (url, token, _) in asked.borrow().iter() {
            assert_eq!(
                *token,
                url.starts_with(super::FIGMA_API),
                "no token to storage: {url}"
            );
        }
        assert_eq!(asked.borrow()[0].2, FIGMA_JSON_LIMIT, "the file's own cap");

        let (mut get, _) = fake(Err(()), 10);
        let (files, _) = fetch_with("K", &mut get).expect("no addresses, still the file");
        assert_eq!(files.len(), 1);

        let (mut get, _) = fake(Ok(ADDRESSES), FIGMA_JSON_LIMIT as usize + 1);
        let refused = fetch_with("K", &mut get).unwrap_err();
        assert!(refused.contains("larger than the 128 MB"), "{refused}");
    }

    /// Figma's answers are worded by what they mean: any status is Figma's own
    /// error, not Figma being out of reach.
    #[test]
    fn a_status_from_figma_is_not_called_unreachable() {
        let said = |n| fetch_failed(ureq::Error::StatusCode(n));
        assert!(said(403).contains("read access"));
        assert!(said(401).contains("did not accept"));
        assert_eq!(
            said(500),
            "Figma answered with an error (500): try again later, or a smaller file"
        );
        assert!(fetch_failed(ureq::Error::ConnectionFailed).contains("could not be reached"));
    }

    /// A 429 says how long Figma asks to wait, read from `Retry-After`, since a
    /// plan's limit can hold for days. flip: `status_failed` ignoring `wait` →
    /// fails at the hours.
    #[test]
    fn a_rate_limit_says_how_long_to_wait() {
        let waits = |s| status_failed(429, s);
        assert!(waits(None).ends_with("in a minute"));
        assert!(waits(Some(600)).ends_with("in 10 minutes"));
        assert!(waits(Some(181_924)).ends_with("in 51 hours"));
        assert!(waits(Some(400_000)).ends_with("in 5 days"));
    }
}

/// A Figma file captured for `mastik-export`'s Figma corpus (`tests/figma-corpus`),
/// by the requests the app makes, plus Figma's own picture of each top-level frame.
/// A tool, not a check: it reaches Figma, so it is ignored and run by hand:
///
/// ```text
/// FIGMA_TOKEN=… FIGMA_CAPTURE=<link> [FIGMA_CAPTURE_NAME=<case>] \
///   cargo test -p mastik-app --bin mastik capture_figma -- --ignored --nocapture
/// ```
#[cfg(test)]
mod capture {
    use super::{FIGMA_API, Got, fetch_with, transport};
    use serde_json::{Value, json};
    use std::path::PathBuf;

    /// The frame kinds Figma draws a picture of, at the top of a page.
    const FRAMES: [&str; 5] = ["FRAME", "COMPONENT", "COMPONENT_SET", "SECTION", "INSTANCE"];

    /// The most frames asked for in one images request.
    const IDS_PER_REQUEST: usize = 50;

    /// Every top-level frame: its id, its page's index, its name, which of the
    /// page's frames of that name it is, and its box on the page.
    fn frames(file: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        let pages = file["document"]["children"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for (page, canvas) in pages.iter().enumerate() {
            let mut seen = std::collections::HashMap::<String, usize>::new();
            for n in canvas["children"].as_array().into_iter().flatten() {
                if !FRAMES.contains(&n["type"].as_str().unwrap_or_default()) {
                    continue;
                }
                let name = n["name"].as_str().unwrap_or_default().to_owned();
                let nth = seen.entry(name.clone()).or_default();
                out.push(json!({
                    "id": n["id"], "page": page, "name": name, "nth": *nth,
                    "box": n["absoluteBoundingBox"],
                }));
                *nth += 1;
            }
        }
        out
    }

    /// Every `imageRef` anywhere in `v`.
    fn image_refs(v: &Value) -> std::collections::HashSet<String> {
        fn walk(v: &Value, out: &mut std::collections::HashSet<String>) {
            match v {
                Value::Object(o) => {
                    for (k, x) in o {
                        match (k.as_str(), x.as_str()) {
                            ("imageRef", Some(r)) => {
                                out.insert(r.to_owned());
                            }
                            _ => walk(x, out),
                        }
                    }
                }
                Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        let mut out = std::collections::HashSet::new();
        walk(v, &mut out);
        out
    }

    /// Writes `file.json`, `images/<ref>`, `renders/<n>.png` and `renders.json`
    /// into `tests/figma-corpus/<case>/`. The file's thumbnail address, a signed
    /// link that expires, is dropped; read the rest before committing it, since
    /// the repository is public.
    #[test]
    #[ignore = "reaches Figma: FIGMA_TOKEN and FIGMA_CAPTURE name the file"]
    fn capture_figma() {
        let token = std::env::var("FIGMA_TOKEN").expect("FIGMA_TOKEN holds a personal token");
        let link = std::env::var("FIGMA_CAPTURE").expect("FIGMA_CAPTURE holds the file's link");
        let key = mastik_core::figma_in::file_key(&link).expect("a Figma file link");
        let agent = crate::infra::net::agent(crate::infra::net::Deadlines::LONG, false);
        let mut get = transport(&agent, &token);
        let (mut files, _) = fetch_with(&key, &mut get).expect("the file arrives");

        let mut file: Value = serde_json::from_slice(&files["file.json"]).expect("JSON");
        if let Some(o) = file.as_object_mut() {
            o.remove("thumbnailUrl");
        }
        let case = std::env::var("FIGMA_CAPTURE_NAME").unwrap_or_else(|_| {
            let name = file["name"].as_str().unwrap_or("figma").to_lowercase();
            name.split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join("-")
        });
        // The name is a folder that is replaced below, so it must be one case's: an
        // empty one, or `..`, would name the corpus or the tests beside it.
        assert!(
            is_case_name(&case),
            "FIGMA_CAPTURE_NAME must name the case, in ASCII letters, digits and `-`: {case:?}"
        );
        let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let kept = crates.join("mastik-export/tests/figma-corpus").join(&case);
        // Written apart and moved in once whole, so a request that fails leaves the
        // old capture as it was.
        let dir = crates
            .join("../target/figma-capture")
            .join(crate::library::ids::mint());
        std::fs::create_dir_all(dir.join("images")).expect("the case folder");
        std::fs::create_dir_all(dir.join("renders")).expect("the renders folder");
        files.insert("file.json".into(), serde_json::to_vec(&file).expect("JSON"));
        // Figma lists every picture the file has ever held; keep those it fills with.
        let used = image_refs(&file);
        files.retain(|name, _| {
            name.strip_prefix("images/")
                .is_none_or(|r| used.contains(r))
        });
        for (name, bytes) in &files {
            std::fs::write(dir.join(name), bytes).expect("an entry written");
        }

        let mut frames = frames(&file);
        let mut drawn = Vec::new();
        for chunk in frames.chunks(IDS_PER_REQUEST) {
            let ids: Vec<String> = chunk
                .iter()
                .map(|f| f["id"].as_str().unwrap_or_default().replace(':', "%3A"))
                .collect();
            let url = format!(
                "{FIGMA_API}/images/{key}?ids={}&format=png&scale=1&use_absolute_bounds=true",
                ids.join(",")
            );
            let answer = get(&url, true, 1 << 20).unwrap_or_else(|e| match e {
                Got::TooLarge => panic!("the images answer is too large"),
                Got::Failed(why) => panic!("{why}"),
            });
            let answer: Value = serde_json::from_slice(&answer).expect("JSON");
            drawn.extend(
                answer["images"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(id, url)| Some((id.clone(), url.as_str()?.to_owned()))),
            );
        }
        for (n, frame) in frames.iter_mut().enumerate() {
            let id = frame["id"].as_str().unwrap_or_default();
            let Some((_, url)) = drawn.iter().find(|(d, _)| d == id) else {
                eprintln!("Figma drew no picture of {id}");
                continue;
            };
            let png = get(url, false, 64 << 20).unwrap_or_else(|_| panic!("{id}'s picture"));
            let name = format!("renders/{n}.png");
            std::fs::write(dir.join(&name), png).expect("a picture written");
            frame["render"] = json!(name);
        }
        let list = serde_json::to_vec_pretty(&frames).expect("JSON");
        std::fs::write(dir.join("renders.json"), list).expect("renders.json written");
        // A recapture replaces the case whole, so no picture of the last one stays.
        if kept.exists() {
            std::fs::remove_dir_all(&kept).expect("the old capture removed");
        }
        std::fs::rename(&dir, &kept).expect("the capture moved into the corpus");
        eprintln!(
            "captured {} frames of {:?} into {}",
            frames.len(),
            file["name"],
            kept.display()
        );
    }

    /// Whether `case` names one folder of the corpus.
    fn is_case_name(case: &str) -> bool {
        !case.is_empty() && case.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    }

    /// A capture's name is one folder inside the corpus, never the corpus or
    /// what holds it.
    #[test]
    fn a_capture_is_named_as_one_folder() {
        assert!(is_case_name("mastik-test-file"));
        for bad in ["", "..", ".", "a/b", "a\\b", "ночь"] {
            assert!(!is_case_name(bad), "{bad:?}");
        }
    }
}
