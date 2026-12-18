//! Another tool's file read in a child process: this binary run as `mastik
//! reader`, handed the file on standard input, answering on standard output.
//!
//! A reader that overflows its stack or fails an allocation aborts its process,
//! and no `catch_unwind` sees either. Each reader carries its own bounds; this is
//! the guard for the input those bounds miss, which then costs the import and
//! not the app. The child only parses: a Figma file is fetched by the app, so
//! the token never reaches it.

use crate::import::figma::read_figma_here;
use crate::import::foreign::{Kind, Read, ReportRow, SourceRow, read_foreign_here};
use mastik_core::foreign::Part;
use mastik_export::pdf_in::{PdfImport, PdfInError, PdfPage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};

/// The subcommand that runs [`serve`]; not in the usage, since only the app
/// itself runs it.
pub(crate) const SUBCOMMAND: &str = "reader";

/// The answer's first bytes, so a test harness's own output ahead of it is
/// skipped and a child that died before answering is told from one that did.
const MAGIC: &[u8] = b"\nMASTIK-READER-1\n";

/// The reading thread's stack: the child does nothing else, so a large one
/// costs nothing and leaves every reader's depth limit far inside it.
const READ_STACK: usize = 64 << 20;

/// The most of an answer the app reads, past what the largest file a reader
/// takes comes back as (2 GiB of pictures, base64 in the saved document), so an
/// answer that would cost the app its memory is refused rather than parsed. A
/// test build's is small enough to reach.
const MAX_ANSWER: u64 = if cfg!(test) { 1 << 20 } else { 4 << 30 };

/// How long the app waits for an answer before it ends the child: a canvas
/// import lands in the order it was asked, so a stuck reader would hold every
/// later paste and drop on its tab, with no cancel. Far past any real file's
/// read; a test build's is short enough to wait out, yet long enough for a
/// debug child reading a fixture while the whole suite runs.
const DEADLINE: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 15 } else { 120 });

/// What the child is asked to read.
pub(crate) enum Request {
    Sketch(Vec<u8>),
    Penpot(Vec<u8>),
    /// A fetched Figma file and its pictures, by the names `figma_in` asks for.
    Figma(BTreeMap<String, Vec<u8>>),
    Pdf(Vec<u8>),
    /// A child that dies before answering (tests only).
    #[cfg(test)]
    Abort,
    /// A child that answers past [`MAX_ANSWER`] (tests only).
    #[cfg(test)]
    Flood,
    /// A child that never answers (tests only).
    #[cfg(test)]
    Hang,
}

/// Why the child gave no reading.
#[derive(Debug, PartialEq)]
pub(crate) enum Failure {
    /// The reader refused the file, saying why in its own words.
    Refused(String),
    /// The child died before answering, or could not be started.
    Stopped(String),
}

impl Failure {
    /// The card's line for a failed read.
    pub(crate) fn message(self) -> String {
        match self {
            Self::Refused(why) => why,
            Self::Stopped(why) => format!("Could not be read: {why}"),
        }
    }
}

/// Read a Sketch, Penpot or fetched Figma file in a child process.
pub(crate) fn foreign(request: Request) -> Result<Read, Failure> {
    let answer = run(&request)?;
    let (meta, doc) = split(&answer).ok_or_else(garbled)?;
    let meta: ForeignMeta = serde_json::from_slice(meta).map_err(|_| garbled())?;
    // Loaded here as any document is, so its limits hold whatever the child did.
    let doc = mastik_core::io::load(doc)
        .map_err(|e| Failure::Refused(format!("Could not be read: {e}")))?;
    let report = meta
        .report
        .into_iter()
        .map(|r| SourceRow {
            part: part_of(r.part),
            row: ReportRow {
                what: r.what,
                count: r.count,
                how: r.how,
            },
            unit: r.unit,
            // A page id that does not read drops its count, as a page left out.
            pages: r
                .pages
                .into_iter()
                .filter_map(|(p, n)| Some((mastik_core::NodeId::from_wire(&p)?, n)))
                .collect(),
        })
        .collect();
    Ok((doc, report, meta.families, meta.name))
}

/// Draw a PDF's pages as SVG (`mastik_export::pdf_in::import`) in a child
/// process: hayro rasterises shadings and decodes pictures there.
pub(crate) fn pdf(bytes: Vec<u8>) -> Result<Result<PdfImport, PdfInError>, Failure> {
    let answer = run(&Request::Pdf(bytes))?;
    let (meta, _) = split(&answer).ok_or_else(garbled)?;
    let meta: PdfMeta = serde_json::from_slice(meta).map_err(|_| garbled())?;
    Ok(match meta {
        PdfMeta::Read {
            pages,
            left_out,
            too_large,
        } => Ok(PdfImport {
            pages: pages
                .into_iter()
                .map(|(svg, w, h)| PdfPage {
                    svg,
                    size: mastik_core::kurbo::Size::new(w, h),
                })
                .collect(),
            left_out,
            too_large,
        }),
        PdfMeta::Encrypted => Err(PdfInError::Encrypted),
        PdfMeta::Unreadable => Err(PdfInError::Unreadable),
        PdfMeta::TooLarge => Err(PdfInError::TooLarge),
    })
}

/// What a foreign reading carries beside its document.
#[derive(Serialize, Deserialize)]
struct ForeignMeta {
    name: Option<String>,
    report: Vec<WireRow>,
    families: Vec<(String, usize)>,
}

/// One [`SourceRow`] on the wire: the part by [`part_code`], the pages by wire id.
#[derive(Serialize, Deserialize)]
struct WireRow {
    part: u8,
    what: String,
    count: String,
    how: String,
    unit: String,
    pages: Vec<(String, usize)>,
}

/// A PDF's reading, whole: its pages are SVG text.
#[derive(Serialize, Deserialize)]
enum PdfMeta {
    Read {
        /// `(svg, width, height)`.
        pages: Vec<(String, f64, f64)>,
        left_out: usize,
        too_large: usize,
    },
    Encrypted,
    Unreadable,
    TooLarge,
}

/// Every report part, in wire order: a part's code is its place here, so the
/// encoder and the decoder read one list.
const PARTS: [Part; 5] = [
    Part::Layers,
    Part::Components,
    Part::Pictures,
    Part::Styles,
    Part::Variables,
];

fn part_code(part: Part) -> u8 {
    // A part missing from `PARTS` crosses as Layers' code, as a code out of
    // range is read back; `parts_cross_the_wire_whole` lists them.
    PARTS.iter().position(|p| *p == part).unwrap_or(0) as u8
}

fn part_of(code: u8) -> Part {
    PARTS.get(code as usize).copied().unwrap_or(Part::Layers)
}

fn garbled() -> Failure {
    Failure::Stopped("the reader's answer did not arrive whole".into())
}

/// The child's command line: this binary, or in a test the test binary
/// re-running its `child` test, which serves.
fn command() -> std::io::Result<std::process::Command> {
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    #[cfg(test)]
    cmd.args(["--exact", "reader::tests::child", "--nocapture"])
        .args(["--test-threads", "1"])
        .env(tests::CHILD_ENV, "1");
    #[cfg(not(test))]
    cmd.arg(SUBCOMMAND);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // A debug build is a console program, which would open a window of its own.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(cmd)
}

/// Run `request` in a child and return the answer after [`MAGIC`].
fn run(request: &Request) -> Result<Vec<u8>, Failure> {
    use std::process::Stdio;
    let stopped = |e: std::io::Error| Failure::Stopped(format!("no reader could be started ({e})"));
    let mut child = command()
        .map_err(stopped)?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(stopped)?;
    // The child in a job object that ends it when this process ends, so a reader
    // left running by a closed card or a quit does not outlive the app. The job
    // ends the child when the guard drops, which is after it has answered. Off
    // Windows the child ends when its reading does; nothing ties it sooner.
    let _tie = crate::platform::kill_on_exit::tie(&child);
    let input = child.stdin.take().expect("piped");
    let mut output = child.stdout.take().expect("piped");
    // The child reads the whole request before it writes, but a child that dies
    // mid-request must not leave this side blocked on a full pipe.
    let mut answer = Vec::new();
    let mut late = false;
    let read = std::thread::scope(|s| {
        s.spawn(move || {
            // Dropping `input` when written tells the child the request is whole.
            let _ = encode(request, &mut std::io::BufWriter::new(input));
        });
        let (done, finished) = std::sync::mpsc::channel();
        let answer = &mut answer;
        let reading = s.spawn(move || {
            let read = (&mut output).take(MAX_ANSWER + 1).read_to_end(answer);
            let _ = done.send(());
            read
        });
        // Ending the child closes its pipes, which ends both threads above.
        if finished.recv_timeout(DEADLINE).is_err() {
            late = true;
            let _ = child.kill();
        }
        reading
            .join()
            .unwrap_or_else(|_| Err(std::io::ErrorKind::Other.into()))
    });
    if late {
        let _ = child.wait();
        return Err(Failure::Stopped(
            "the reader took too long on it, so it was stopped".into(),
        ));
    }
    // A child still writing past the cap would block on the pipe for ever.
    if answer.len() as u64 > MAX_ANSWER {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::Stopped(
            "what it holds is too large to bring in".into(),
        ));
    }
    let status = child.wait();
    let died = || {
        Failure::Stopped(
            "the reader stopped on it, so the file may be damaged or built to crash a reader"
                .into(),
        )
    };
    if read.is_err() || !status.as_ref().is_ok_and(|s| s.success()) {
        log::warn!(target: "mastik", "reader child ended with {status:?}");
        return Err(died());
    }
    let Some(at) = answer.windows(MAGIC.len()).position(|w| w == MAGIC) else {
        return Err(died());
    };
    let mut answer = answer.split_off(at + MAGIC.len());
    match answer.first() {
        Some(0) => Ok(answer.split_off(1)),
        Some(1) => Err(Failure::Refused(
            String::from_utf8_lossy(&answer[1..]).into_owned(),
        )),
        _ => Err(garbled()),
    }
}

/// The child's side: read one request from standard input, answer it on
/// standard output. Returns the process's exit code.
pub(crate) fn serve() -> i32 {
    let mut bytes = Vec::new();
    if std::io::stdin().lock().read_to_end(&mut bytes).is_err() {
        return 2;
    }
    let Some(request) = decode(&bytes) else {
        return 2;
    };
    drop(bytes);
    // On a thread of its own: the readers' depth limits are set for a worker's
    // stack, and the main thread's is 1 MiB on Windows.
    let Ok(Ok(answer)) = std::thread::Builder::new()
        .stack_size(READ_STACK)
        .spawn(move || answer(request))
        .map(std::thread::JoinHandle::join)
    else {
        return 2;
    };
    let mut out = std::io::stdout().lock();
    if out
        .write_all(MAGIC)
        .and_then(|()| out.write_all(&answer))
        .and_then(|()| out.flush())
        .is_err()
    {
        return 2;
    }
    0
}

/// `request` read here, as the status byte and what follows it.
fn answer(request: Request) -> Vec<u8> {
    let foreign = |read: Result<Read, String>| match read {
        Ok((doc, report, families, name)) => match mastik_core::io::save(&doc) {
            Ok(doc) => {
                let meta = ForeignMeta {
                    name,
                    report: report
                        .into_iter()
                        .map(|r| WireRow {
                            part: part_code(r.part),
                            what: r.row.what,
                            count: r.row.count,
                            how: r.row.how,
                            unit: r.unit,
                            pages: r.pages.iter().map(|(p, n)| (p.to_wire(), *n)).collect(),
                        })
                        .collect(),
                    families,
                };
                ok(&serde_json::to_vec(&meta).unwrap_or_default(), &doc)
            }
            Err(e) => refused(&format!("Could not be read: {e}")),
        },
        Err(why) => refused(&why),
    };
    match request {
        Request::Sketch(bytes) => foreign(read_foreign_here(Kind::Sketch, &bytes)),
        Request::Penpot(bytes) => foreign(read_foreign_here(Kind::Penpot, &bytes)),
        Request::Figma(files) => foreign(read_figma_here(files)),
        Request::Pdf(bytes) => {
            let meta = match mastik_export::pdf_in::import(bytes) {
                Ok(pdf) => PdfMeta::Read {
                    pages: pdf
                        .pages
                        .into_iter()
                        .map(|p| (p.svg, p.size.width, p.size.height))
                        .collect(),
                    left_out: pdf.left_out,
                    too_large: pdf.too_large,
                },
                Err(PdfInError::Encrypted) => PdfMeta::Encrypted,
                Err(PdfInError::Unreadable) => PdfMeta::Unreadable,
                Err(PdfInError::TooLarge) => PdfMeta::TooLarge,
            };
            ok(&serde_json::to_vec(&meta).unwrap_or_default(), &[])
        }
        #[cfg(test)]
        Request::Abort => std::process::abort(),
        #[cfg(test)]
        Request::Flood => vec![0; 2 * MAX_ANSWER as usize],
        #[cfg(test)]
        Request::Hang => loop {
            std::thread::park();
        },
    }
}

fn ok(meta: &[u8], doc: &[u8]) -> Vec<u8> {
    let mut out = vec![0];
    put(&mut out, meta);
    put(&mut out, doc);
    out
}

fn refused(why: &str) -> Vec<u8> {
    let mut out = vec![1];
    out.extend_from_slice(why.as_bytes());
    out
}

/// An answer's two length-prefixed parts.
fn split(mut answer: &[u8]) -> Option<(&[u8], &[u8])> {
    let meta = take(&mut answer)?;
    let doc = take(&mut answer)?;
    Some((meta, doc))
}

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn take<'a>(from: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (len, rest) = from.split_first_chunk::<8>()?;
    let len = usize::try_from(u64::from_le_bytes(*len)).ok()?;
    if len > rest.len() {
        return None;
    }
    let (bytes, rest) = rest.split_at(len);
    *from = rest;
    Some(bytes)
}

/// A request as a tag byte and its named entries, written piece by piece so a
/// large file is not copied whole first.
fn encode(request: &Request, out: &mut impl std::io::Write) -> std::io::Result<()> {
    let (tag, entries): (u8, Vec<(&str, &[u8])>) = match request {
        Request::Sketch(b) => (b'S', vec![("", b)]),
        Request::Penpot(b) => (b'P', vec![("", b)]),
        Request::Figma(files) => (
            b'F',
            files
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_slice()))
                .collect(),
        ),
        Request::Pdf(b) => (b'D', vec![("", b)]),
        #[cfg(test)]
        Request::Abort => (b'!', Vec::new()),
        #[cfg(test)]
        Request::Flood => (b'~', Vec::new()),
        #[cfg(test)]
        Request::Hang => (b'z', Vec::new()),
    };
    out.write_all(&[tag])?;
    out.write_all(&(entries.len() as u64).to_le_bytes())?;
    for (name, bytes) in entries {
        for part in [name.as_bytes(), bytes] {
            out.write_all(&(part.len() as u64).to_le_bytes())?;
            out.write_all(part)?;
        }
    }
    out.flush()
}

fn decode(bytes: &[u8]) -> Option<Request> {
    let (&tag, mut rest) = bytes.split_first()?;
    let (count, after) = rest.split_first_chunk::<8>()?;
    rest = after;
    let mut entries = BTreeMap::new();
    for _ in 0..u64::from_le_bytes(*count) {
        let name = String::from_utf8(take(&mut rest)?.to_vec()).ok()?;
        entries.insert(name, take(&mut rest)?.to_vec());
    }
    let mut one = || entries.remove("");
    Some(match tag {
        b'S' => Request::Sketch(one()?),
        b'P' => Request::Penpot(one()?),
        b'D' => Request::Pdf(one()?),
        b'F' => Request::Figma(entries),
        #[cfg(test)]
        b'!' => Request::Abort,
        #[cfg(test)]
        b'~' => Request::Flood,
        #[cfg(test)]
        b'z' => Request::Hang,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every report part crosses to the child and back as itself. The match
    /// stops compiling on a new `Part`, whose place is in `PARTS` too.
    /// flip: drop `Part::Styles` from `PARTS` (and its length) → fails at its
    /// round trip.
    #[test]
    fn parts_cross_the_wire_whole() {
        for part in [
            Part::Layers,
            Part::Components,
            Part::Pictures,
            Part::Styles,
            Part::Variables,
        ] {
            match part {
                Part::Layers
                | Part::Components
                | Part::Pictures
                | Part::Styles
                | Part::Variables => {}
            }
            assert_eq!(part_of(part_code(part)), part, "{part:?}");
        }
    }

    /// The variable that tells the test binary's `child` test to serve.
    pub(super) const CHILD_ENV: &str = "MASTIK_READER_CHILD";

    /// Not a test: the child that `command` runs in a test build. It serves only
    /// when the parent's variable is set, and exits before the harness reports.
    #[test]
    fn child() {
        if std::env::var_os(CHILD_ENV).is_some() {
            std::process::exit(serve());
        }
    }

    /// A child that dies before answering is a failed read, not the app's
    /// death. flip: `run` answering in this process instead of a child → the
    /// test binary aborts.
    #[test]
    fn a_child_that_dies_is_a_stopped_read() {
        let got = run(&Request::Abort);
        assert!(matches!(got, Err(Failure::Stopped(_))), "{got:?}");
    }

    /// An answer past the cap is a stopped read, the child ended rather than
    /// left blocked on its pipe. flip: drop the cap check in `run` → the test
    /// hangs, waiting on a child blocked on its full pipe. Reading to the end
    /// instead of stopping at the cap does not bite: what it costs is memory,
    /// unseen here.
    #[test]
    fn an_answer_past_the_cap_is_a_stopped_read() {
        let got = run(&Request::Flood);
        assert!(
            matches!(&got, Err(Failure::Stopped(why)) if why.contains("too large")),
            "{got:?}"
        );
    }

    /// A child that never answers is ended at the deadline, a stopped read.
    /// flip: drop the deadline in `run` → the test hangs.
    #[test]
    fn a_child_past_the_deadline_is_a_stopped_read() {
        let started = std::time::Instant::now();
        let got = run(&Request::Hang);
        assert!(
            matches!(&got, Err(Failure::Stopped(why)) if why.contains("too long")),
            "{got:?}"
        );
        assert!(
            started.elapsed() >= DEADLINE,
            "ended at the deadline, not before"
        );
    }

    /// A refusal crosses in the reader's own words.
    #[test]
    fn a_refusal_keeps_its_words() {
        let Err(Failure::Refused(why)) = foreign(Request::Sketch(b"not a zip".to_vec())) else {
            panic!("refused");
        };
        assert_eq!(why, "Not a Sketch document: it does not open as one");
    }

    /// A request survives its encoding, entries and all.
    #[test]
    fn a_request_round_trips() {
        let files = BTreeMap::from([
            ("file.json".to_owned(), b"{}".to_vec()),
            ("images/a".to_owned(), vec![0, 1, 2]),
        ]);
        let encoded = |r: &Request| {
            let mut out = Vec::new();
            encode(r, &mut out).expect("a Vec takes it");
            out
        };
        let Some(Request::Figma(back)) = decode(&encoded(&Request::Figma(files.clone()))) else {
            panic!("a Figma request");
        };
        assert_eq!(back, files);
        assert!(
            decode(&encoded(&Request::Pdf(vec![7])))
                .is_some_and(|r| matches!(r, Request::Pdf(b) if b == [7]))
        );
        assert!(decode(b"S\x05").is_none(), "a cut request is refused");
    }
}
