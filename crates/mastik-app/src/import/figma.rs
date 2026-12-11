//! Figma's REST client: a file and its pictures fetched by key with a personal
//! token, and the fetched files read into a document in the reading child.

use super::foreign::{Pictures, Read, ReportRow};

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
    // A status is read here, since a 429's `Retry-After` says how long to wait.
    let agent = crate::infra::net::agent(crate::infra::net::Deadlines::LONG, false);
    fetch_with(key, &mut |url, with_token, max| {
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
    })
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
    let report = read
        .report
        .into_iter()
        .map(|u| {
            let row = ReportRow {
                what: u.what.to_owned(),
                count: u.count,
                how: u.how.to_owned(),
            };
            (u.part, row)
        })
        .collect();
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
