//! Random input, the same for the same seed: whatever a person does in whatever
//! order, nothing panics, the document stays sound, and undoing everything gives
//! back the document it started from.
//!
//! Each act is a command of `driver::agent`, so a failure prints a script that
//! does it again.

use super::{Driver, agent, on_a_deep_stack};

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
/// leaves the document (its tab, the library, the window).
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
];

const TYPED: &[&str] = &[
    "0", "12", "-7.5", "1e9", "50%", "hello", "*", "#ff0000", "(3+4)*2",
];

/// How often a run is unwound: often enough that a fault is near its act.
const UNWIND: usize = 25;

/// The next random command.
fn next(d: &Driver, dice: &mut Dice) -> String {
    let canvas = d.app.canvas_rect;
    let on_canvas = |dice: &mut Dice| {
        // Left of the inspector, which floats over the canvas.
        let x = canvas.min.x + 30.0 + dice.roll(740) as f32;
        let y = canvas.min.y + 30.0 + dice.roll(740) as f32;
        format!("{x},{y}")
    };
    match dice.roll(10) {
        0..=2 => format!("key {}", dice.pick(KEYS)),
        3 | 4 => format!("drag {} {}", on_canvas(dice), on_canvas(dice)),
        5 => format!("click {}", on_canvas(dice)),
        6 => format!("dblclick {}", on_canvas(dice)),
        7 => format!("type {}", dice.pick(TYPED)),
        _ => {
            // Under the tab strip, whose controls leave the document.
            let mut controls = d.seen().controls;
            controls.retain(|c| c.enabled && c.rect.min.y > 40.0);
            if controls.is_empty() {
                return "key Escape".into();
            }
            let c = dice.pick(&controls);
            let verb = match dice.roll(6) {
                0 => "rclick",
                _ => "click",
            };
            format!("{verb} {},{}  # {}", c.at.x, c.at.y, c.name())
        }
    }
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

/// Do each command `next` gives, until it gives none or the document is left by a
/// door this does not know, noting them in `script`. Answers how many edits stand,
/// or what went wrong.
fn play(
    script: &mut Vec<String>,
    mut next: impl FnMut(&Driver, usize) -> Option<String>,
) -> Result<usize, String> {
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut d = Driver::new("monkey");
        let front = d.app.front_tab();
        while let Some(line) = next(&d, script.len()) {
            script.push(line.clone());
            agent::run(&mut d, &line)?;
            d.check_document()?;
            if d.closed || d.app.front_tab() != front || d.app.view != crate::app::View::Editor {
                break;
            }
        }
        Ok(d.app.session.history.done().count())
    }));
    ran.unwrap_or_else(|_| Err("panicked".into()))
}

/// Run `acts` random commands from `seed`. Answers how many edits stand, or the
/// failure with the shortest script found that still ends in it.
fn run(seed: u64, acts: usize) -> Result<usize, String> {
    let mut dice = Dice(seed);
    let mut script = Vec::new();
    let start = starts(seed);
    let ran = play(&mut script, |d, n| match n {
        _ if n < start.len() => Some(start[n].into()),
        _ if n >= start.len() + acts => None,
        _ if n % UNWIND == UNWIND - 1 => Some("unwind".into()),
        _ => Some(next(d, &mut dice)),
    });
    let why = match ran {
        Ok(edits) => {
            println!(
                "seed {seed}: {} commands, {edits} edits stand",
                script.len()
            );
            return Ok(edits);
        }
        Err(why) => why,
    };
    let (script, why) = shrink(script, why);
    Err(format!("seed {seed}: {why}\nafter\n{}", script.join("\n")))
}

/// Leave out of `script` whatever it fails the same way without, for a minute at
/// most: halves first, then smaller runs of commands, then each.
fn shrink(mut script: Vec<String>, mut why: String) -> (Vec<String>, String) {
    // What failed, without the place in the file it showed at.
    let kind = |why: &str| why.split(", from line").next().map(str::to_owned);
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

/// A short run from each start with every test run. flip: `MastikApp::undo` refusing the last
/// step left → fails at "do not empty the history".
#[test]
fn random_input_leaves_the_document_sound() {
    let run = |seed| on_a_deep_stack(|| run(seed, 50));
    let runs = (0..4).map(|seed| run(seed).unwrap_or_else(|e| panic!("{e}")));
    let edits: usize = runs.sum();
    assert!(edits > 20, "the runs edit: {edits} steps");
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
