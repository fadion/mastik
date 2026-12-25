//! Random input, the same for the same seed: whatever a person does in whatever
//! order, nothing panics, the document stays sound, closing and opening it again
//! keeps it and its history, and undoing everything gives back the document it
//! started from.
//!
//! Each act is a command of `driver::agent`, so a failure prints a script that
//! does it again.

use super::{Driver, agent, on_a_deep_stack};
use crate::app::View;
use std::collections::VecDeque;

/// A run's own numbers (SplitMix64), so a failure is its seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % sides as u64) as usize
    }

    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.roll(of.len())]
    }
}

/// Keys a person presses: the tools, the edits, and the ways out. None that
/// leaves the document, which `new`, `tab` and `reopen` do.
const KEYS: &[&str] = &[
    "V",
    "R",
    "O",
    "F",
    "T",
    "L",
    "P",
    "Escape",
    "Escape",
    "Enter",
    "Tab",
    "Delete",
    "ArrowLeft",
    "ArrowDown",
    "Shift+ArrowRight",
    "Ctrl+A",
    "Ctrl+C",
    "Ctrl+X",
    "Ctrl+V",
    "Ctrl+D",
    "Ctrl+G",
    "Ctrl+Shift+G",
    "Ctrl+Alt+G",
    "Ctrl+Alt+K",
    "Ctrl+Alt+B",
    "Shift+A",
    "Ctrl+Z",
    "Ctrl+Z",
    "Ctrl+Shift+Z",
    "Ctrl+K",
    "A",
    "K",
    "S",
    "J",
    "Shift+P",
    "Shift+S",
    "Shift+Tab",
    "Shift+D",
    "5",
    "Shift+4",
    "Alt+H",
    "Alt+Shift+T",
    "Ctrl+E",
    "Ctrl+Alt+M",
    "Ctrl+Alt+U",
    "Ctrl+Alt+S",
    "Ctrl+OpenBracket",
    "Ctrl+ArrowRight",
    "Ctrl+1",
    "Ctrl+PageDown",
    "Ctrl+PageUp",
];

/// Commands a person finds in the palette, for the features no key above opens.
/// None that leaves the document but for `play`'s own doors, and none that opens
/// *Settings* (`next`).
const COMMANDS: &[&str] = &[
    "accept kit updates",
    "add variant",
    "batch rename",
    "blend shapes",
    "clean up",
    "combine as variants",
    "colour review",
    "convert to path",
    "copy properties",
    "data tables",
    "detach instance",
    "edit points",
    "fill with content",
    "find in text",
    "flip horizontal",
    "insert chart",
    "flatten chart",
    "make a list from a new table",
    "make this a kit",
    "new page",
    "next page",
    "outline shape",
    "outline stroke",
    "paste in place",
    "paste properties",
    "paste to replace",
    "pixel fit",
    "play prototype",
    "previous page",
    "prototype mode",
    "push all to main",
    "repeat around origin",
    "repeat in a grid",
    "reset all",
    "select same fill",
    "slice selection",
    "styles and variables",
    "tidy up",
    "transform again",
    "warp",
];

const TYPED: &[&str] = &[
    "0", "12", "-7.5", "1e9", "50%", "hello", "*", "#ff0000", "(3+4)*2",
];

/// How often a run is unwound: often enough that a fault is near its act.
const UNWIND: usize = 25;

/// Fields of the inspector's, by their labels.
const FIELDS: &[&str] = &["X", "Y", "W", "H", "L", "T", "Duration"];

/// A random layer of the page selected; a rectangle's tool when it has none.
fn select(d: &Driver, dice: &mut Dice) -> String {
    let doc = &d.app.session.doc;
    let page = doc.get(d.app.session.page);
    let mut open: Vec<_> = page.iter().flat_map(|p| p.children()).copied().collect();
    let mut names = Vec::new();
    while let Some(node) = open.pop().and_then(|id| doc.get(id)) {
        names.push(node.name());
        // A chart's parts are its own to make, and few commands take one.
        if node.chart().is_none() {
            open.extend(node.children());
        }
    }
    match names.is_empty() {
        true => "key R".into(),
        false => format!("select {}", dice.pick(&names)),
    }
}

/// The next command: what is left of the last act in `rest`, or a new act's first.
fn next(d: &Driver, dice: &mut Dice, rest: &mut VecDeque<String>) -> String {
    // Saved, a base folder typed at random would be made on this machine and the
    // library moved to it. The sweep covers the card.
    if d.app.modals.settings.is_some() || d.app.library_settings.is_some() {
        return "key Escape".into();
    }
    // The library is passed through; the sweep covers its controls.
    if d.app.view == View::Dashboard {
        return "tab next".into();
    }
    if rest.is_empty() {
        rest.extend(act(d, dice));
    }
    rest.pop_front().expect("an act is a command at least")
}

/// A random act of a command or a few, as a person does them: what a command is
/// for is selected first, and what is typed is entered.
fn act(d: &Driver, dice: &mut Dice) -> Vec<String> {
    let canvas = d.app.canvas_rect;
    let on_canvas = |dice: &mut Dice| {
        // Left of the inspector, which floats over the canvas.
        let x = canvas.min.x + 30.0 + dice.roll(740) as f32;
        let y = canvas.min.y + 30.0 + dice.roll(740) as f32;
        format!("{x},{y}")
    };
    // A card left up holds most of the rest off.
    if super::sweep::up(d).is_some() && dice.roll(4) == 0 {
        return vec!["key Escape".into()];
    }
    let entered = |first: String, dice: &mut Dice| match dice.roll(3) {
        0 => vec![first],
        _ => vec![first, "key Enter".into()],
    };
    let one = match dice.roll(20) {
        0..=5 => format!("key {}", dice.pick(KEYS)),
        6..=8 => format!("drag {} {}", on_canvas(dice), on_canvas(dice)),
        9 => format!("click {}", on_canvas(dice)),
        10 => format!("dblclick {}", on_canvas(dice)),
        11 => return entered(format!("type {}", dice.pick(TYPED)), dice),
        12 | 13 => {
            let mut all = vec![select(d, dice)];
            all.extend(entered(format!("command {}", dice.pick(COMMANDS)), dice));
            return all;
        }
        14 => {
            let seen = d.seen();
            let takes = |name: &str| seen.field(name).is_some_and(|c| c.enabled);
            let here = FIELDS.iter().filter(|name| takes(name));
            match here.collect::<Vec<_>>()[..] {
                [] => select(d, dice),
                ref here => format!("fill {} = {}", dice.pick(here), dice.pick(TYPED)),
            }
        }
        15 => match dice.roll(6) {
            0 | 1 => "reopen".into(),
            2 => "new".into(),
            3 => "tab back".into(),
            _ => "tab next".into(),
        },
        _ => {
            // Under the tab strip, whose controls leave the document. Restoring a
            // version starts its history again, so nothing is left to unwind.
            let mut controls = d.seen().controls;
            controls.retain(|c| c.enabled && c.rect.min.y > 40.0 && !c.name().ends_with("Restore"));
            if controls.is_empty() {
                return vec!["key Escape".into()];
            }
            let c = dice.pick(&controls);
            let verb = match dice.roll(6) {
                0 => "rclick",
                _ => "click",
            };
            format!("{verb} {},{}  # {}", c.at.x, c.at.y, c.name())
        }
    };
    vec![one]
}

/// What a run starts from, by its seed: the starter as it is, or with more kinds
/// of layer on it, whose making is undone and redone with the rest.
fn starts(seed: u64) -> &'static [&'static str] {
    const COMPONENT: &[&str] = &[
        "key R",
        "drag @20,20 @120,100",
        "key Ctrl+Alt+K",
        "key Ctrl+D",
        "key Ctrl+D",
    ];
    const LAYOUT: &[&str] = &["select Frame 1", "key Shift+A", "key Ctrl+D"];
    const CHART: &[&str] = &["key J", "drag @40,240 @340,400"];
    let all = [&[][..], COMPONENT, LAYOUT, CHART];
    all[(seed % all.len() as u64) as usize]
}

/// What a run came to, so one that did nothing does not read as sound.
#[derive(Default, Debug)]
struct Did {
    /// How many commands left a step more to undo.
    edits: usize,
    /// How often a document with steps to undo was saved, closed and brought back.
    reopened: usize,
    /// How often one with none was.
    reopened_bare: usize,
    /// How often something on screen kept a `reopen` from trying.
    held: usize,
    /// How often another tab came forward.
    left: usize,
    /// The most pages a document had.
    pages: usize,
}

/// Do each command `next` gives, until it gives none or the document is left by a
/// door this does not know, noting them in `script`. Answers what they did, or what
/// went wrong.
fn play(
    script: &mut Vec<String>,
    mut next: impl FnMut(&Driver, usize) -> Option<String>,
) -> Result<Did, String> {
    note_panics();
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut d = Driver::new("monkey");
        let mut did = Did::default();
        d.keep_every_step();
        while let Some(line) = next(&d, script.len()) {
            script.push(line.clone());
            let steps = |d: &Driver| d.app.session.history.done().count();
            let (front, had) = (d.app.front_tab(), steps(&d));
            let said = agent::step(&mut d, &line)?;
            let stayed = d.app.front_tab() == front;
            did.edits += usize::from(stayed && steps(&d) > had);
            did.reopened += usize::from(said == agent::REOPENED && had > 0);
            did.reopened_bare += usize::from(said == agent::REOPENED && had == 0);
            did.held += usize::from(said.starts_with(agent::HELD));
            did.left += usize::from(line.starts_with("tab") && !stayed);
            did.pages = did.pages.max(d.app.session.doc.pages().len());
            let library = d.app.view == View::Dashboard;
            if d.closed || !(library || d.knows_the_front()) {
                break;
            }
        }
        Ok(did)
    }));
    ran.unwrap_or_else(|panic| {
        let said = panic.downcast_ref::<String>().map(String::as_str);
        let said = said.or(panic.downcast_ref::<&str>().copied());
        let line = said.and_then(|s| s.lines().next()).unwrap_or_default();
        Err(format!("{PANICKED}{}: {line}", PANIC_PLACE.take()))
    })
}

/// How a panic's fault begins, before its place and message.
const PANICKED: &str = "panicked at ";

thread_local! {
    /// Where this thread last panicked, as `file:line`.
    static PANIC_PLACE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Note where each panic is, beside what the hook in place does with it.
fn note_panics() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let place = info.location();
            let place = place.map(|l| format!("{}:{}", l.file(), l.line()));
            PANIC_PLACE.set(place.unwrap_or_default());
            before(info);
        }));
    });
}

/// What failed: a panic by its place, whatever it said; anything else by its
/// words, without the line of the file it showed at or any count.
fn kind(why: &str) -> String {
    if let Some(panic) = why.strip_prefix(PANICKED) {
        return panic.split(": ").next().unwrap_or_default().to_owned();
    }
    let what = why.split(", from line").next().unwrap_or_default();
    what.replace(|c: char| c.is_ascii_digit(), "")
}

/// Run `acts` random commands from `seed`. Answers what they did, or the failure
/// with the shortest script found that still ends in it.
fn run(seed: u64, acts: usize) -> Result<Did, String> {
    let mut dice = Dice(seed);
    let mut script = Vec::new();
    let start = starts(seed);
    let mut rest = VecDeque::new();
    let ran = play(&mut script, |d, n| match n {
        _ if n < start.len() => Some(start[n].into()),
        // Every run ends in both, whatever its dice gave it.
        _ if n == start.len() + acts => Some("reopen".into()),
        _ if n == start.len() + acts + 1 && d.knows_the_front() => Some("unwind".into()),
        _ if n > start.len() + acts => None,
        _ if n % UNWIND == UNWIND - 1 && d.knows_the_front() => Some("unwind".into()),
        _ => Some(next(d, &mut dice, &mut rest)),
    });
    let why = match ran {
        Ok(did) => {
            println!("seed {seed}: {} commands, {did:?}", script.len());
            return Ok(did);
        }
        Err(why) => why,
    };
    let (script, why) = shrink(script, why);
    Err(format!("seed {seed}: {why}\nafter\n{}", script.join("\n")))
}

/// Leave out of `script` whatever it fails the same way without, for a minute at
/// most: halves first, then smaller runs of commands, then each.
fn shrink(mut script: Vec<String>, mut why: String) -> (Vec<String>, String) {
    let start = std::time::Instant::now();
    let mut size = script.len() / 2;
    while size > 0 {
        let mut at = 0;
        while at < script.len() {
            if start.elapsed().as_secs() > 60 {
                return (script, why);
            }
            let end = (at + size).min(script.len());
            let fewer = [&script[..at], &script[end..]].concat();
            let mut done = Vec::new();
            match play(&mut done, |_, n| fewer.get(n).cloned()) {
                // `done` ends where it failed.
                Err(e) if kind(&e) == kind(&why) => (script, why) = (done, e),
                _ => at = end,
            }
        }
        size /= 2;
    }
    (script, why)
}

/// Shrinking takes a shorter script only for the same fault: another panic, or
/// another field undone wrong, is another.
/// flip: `kind` reading a panic by its message → fails at "two panics".
#[test]
fn two_faults_that_read_alike_are_told_apart() {
    let fault = |at: &str, field: &str| {
        let panic = format!("{PANICKED}src/{at}: called `Option::unwrap()` on a `None` value");
        let undo = "undoing every step does not give the document back at";
        [panic, format!("{undo} {field}, from line {at}:\n{{")]
    };
    let [panic, undo] = fault("a.rs:12", "\"fills\"");
    let [other_panic, other_undo] = fault("a.rs:90", "\"name\"");
    assert_ne!(kind(&panic), kind(&other_panic), "two panics");
    assert_ne!(kind(&undo), kind(&other_undo), "two fields");
    let [_, elsewhere] = fault("a.rs:90", "\"fills\"");
    assert_eq!(kind(&undo), kind(&elsewhere), "one field, further down");
}

/// A short run from each start with every test run.
/// flip: `MastikApp::undo` refusing the last step left → fails at "do not empty
/// the history"; `kept_history` keeping a step too few → "steps come back".
#[test]
fn random_input_leaves_the_document_sound() {
    let run = |seed| on_a_deep_stack(|| run(seed, 50));
    let runs = (0..4).map(|seed| run(seed).unwrap_or_else(|e| panic!("{e}")));
    let runs: Vec<Did> = runs.collect();
    let sum = |of: fn(&Did) -> usize| runs.iter().map(of).sum::<usize>();
    assert!(sum(|d| d.edits) > 20, "the runs edit: {runs:?}");
    assert!(sum(|d| d.reopened) > 0, "and save and reopen: {runs:?}");
    assert!(sum(|d| d.left) > 0, "and go between tabs: {runs:?}");
}

/// A long search, for `MASTIK_MONKEY=<first seed>..<last>`.
#[test]
#[ignore = "a tool: MASTIK_MONKEY=100..120 cargo test -p mastik-app --bin mastik -- driver::monkey --ignored"]
fn random_input_at_length() {
    let seeds = std::env::var("MASTIK_MONKEY").expect("MASTIK_MONKEY=<first>..<last>");
    let (first, last) = seeds.split_once("..").expect("<first>..<last>");
    let seed = |s: &str| s.parse::<u64>().expect("a seed");
    let runs = (seed(first)..seed(last)).map(|seed| on_a_deep_stack(|| run(seed, 150)));
    let faults: Vec<String> = runs.filter_map(Result::err).collect();
    assert!(faults.is_empty(), "{}", faults.join("\n\n"));
}
