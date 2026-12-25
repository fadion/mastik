//! The app driven by commands from a file, for an agent to look at the chrome it
//! is changing without a window (`docs/design/testing.md`, *The driver*).

use super::{Driver, Reopen};
use eframe::egui;
use egui::{Pos2, pos2, vec2};
use mastik_core::NodeId;
use mastik_core::kurbo::Point;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::time::{Duration, Instant};

/// The file of commands.
const SCRIPT: &str = "MASTIK_DRIVE";
/// Set, the file is followed as it grows, until `quit`.
const FOLLOW: &str = "MASTIK_DRIVE_FOLLOW";
/// How long a followed file may stay as it is: a run left behind holds the test
/// binary, which the next build has to replace.
const IDLE: Duration = Duration::from_secs(600);

/// What `reopen` says when it did.
pub(super) const REOPENED: &str = "reopened";
/// How `reopen`'s answer begins when something on screen kept it from trying.
pub(super) const HELD: &str = "not reopened: ";

const HELP: &str = "\
controls [TEXT]        list the controls on screen (those naming TEXT)
layers                 the page's layers, the selected marked
status                 the status line, undo steps and the document's health
click NAME|X,Y|@X,Y    click a control by its text or icon:name, a screen point,
                       or @ a point on the canvas; NAME #2 for the second match
rclick, dblclick, hover  the same
drag FROM TO           between two points
scroll X,Y DY          the wheel over a point; negative goes down
key CHORD              Ctrl+Shift+Z, Escape, R
type TEXT              into what holds the keyboard
fill LABEL = VALUE     a field by its label, then Enter
select NAME            the layers of that name
command WORDS          the first command the palette finds for them
new                    a new document, in a tab of its own
tab next|back          the tab beside, the library's among them
reopen                 save, close the tab and bring it back, checking both;
                       says what holds it when something on screen does
unwind                 undo every step and redo it, checking the document
open PATH              a copy of a .mastik file
theme dark|light       size W H       wait SECONDS
shot PATH [X Y W H]    a picture of the window, or a part of it (Windows)
quit";

/// Runs the commands in the file `MASTIK_DRIVE` names, a line each; `help` lists
/// them. Stops at the first that fails, unless the file is followed.
#[test]
#[ignore = "a tool: MASTIK_DRIVE=<file> cargo test -p mastik-app --bin mastik -- driver::agent::drive --ignored --nocapture"]
fn drive() {
    super::on_a_deep_stack(drive_the_file);
}

fn drive_the_file() {
    let path = std::env::var(SCRIPT).expect("MASTIK_DRIVE names a file of commands");
    let follow = std::env::var_os(FOLLOW).is_some();
    #[cfg(windows)]
    let mut d = Driver::with_pictures("agent");
    #[cfg(not(windows))]
    let mut d = Driver::new("agent");
    d.keep_every_step();
    let mut file = std::fs::File::open(&path).expect("the file of commands opens");
    let (mut read, mut unread) = (0, String::new());
    let mut last = Instant::now();
    loop {
        let mut more = String::new();
        file.seek(SeekFrom::Start(read)).expect("seek");
        read += file.read_to_string(&mut more).expect("the commands read") as u64;
        if !more.is_empty() {
            last = Instant::now();
        }
        unread.push_str(&more);
        if !follow {
            unread.push('\n');
        }
        // A line still being written waits for its end.
        while let Some(end) = unread.find('\n') {
            let line = unread[..end].trim().to_owned();
            unread.drain(..=end);
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            println!("> {line}");
            if line == "quit" {
                return;
            }
            match step(&mut d, &line) {
                Ok(said) if said.is_empty() => {}
                Ok(said) => println!("{said}"),
                Err(e) if follow => println!("error: {e}"),
                Err(e) => panic!("{line}: {e}"),
            }
        }
        if !follow || last.elapsed() > IDLE {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// `run`, then `Driver::check_after`: what a script replays and a random run plays,
/// so a fault one finds the other does too.
pub(super) fn step(d: &mut Driver, line: &str) -> Result<String, String> {
    let before = d.stands_at();
    let said = run(d, line)?;
    d.check_after(before)?;
    Ok(said)
}

/// Carry out one command, answering what it says. After two spaces and a `#`,
/// a line's end is a note.
fn run(d: &mut Driver, line: &str) -> Result<String, String> {
    let line = line.split_once("  #").map_or(line, |(l, _)| l);
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    let rest = rest.trim();
    match verb {
        "help" => return Ok(HELP.into()),
        "controls" => {
            let all = d.describe();
            let lines: Vec<&str> = all.lines().filter(|l| l.contains(rest)).collect();
            return Ok(lines.join("\n"));
        }
        "layers" => return Ok(layers(d)),
        "status" => return Ok(status(d)),
        "click" => {
            let at = target(d, rest)?;
            d.click_at(at);
        }
        "rclick" => {
            let at = target(d, rest)?;
            d.right_click_at(at);
        }
        "dblclick" => {
            let at = target(d, rest)?;
            d.double_click_at(at);
        }
        "hover" => {
            // A disabled control's tooltip gives its reason.
            let (at, _) = place(d, rest)?;
            d.move_to(at);
            // A tooltip waits for a still pointer.
            d.pass(1.0);
            d.settle();
        }
        "drag" => {
            let (from, to) = rest.split_once(' ').ok_or("drag FROM TO")?;
            let point = |s: &str| point(d, s.trim()).ok_or(format!("{s:?} is no point"));
            let (from, to) = (point(from)?, point(to)?);
            d.drag(from, to);
        }
        "scroll" => {
            let (at, by) = rest.split_once(' ').ok_or("scroll X,Y DY")?;
            let at = point(d, at).ok_or("scroll X,Y DY")?;
            d.scroll(at, vec2(0.0, number(by)?));
        }
        "key" => {
            let (modifiers, key) = super::parse_chord(rest)?;
            d.press_key(modifiers, key);
        }
        "type" => d.type_text(rest),
        "fill" => {
            let (label, value) = rest.split_once('=').ok_or("fill LABEL = VALUE")?;
            d.try_fill(label.trim(), value.trim())?;
        }
        "select" => {
            let found = d.layers_named(rest);
            if found.is_empty() {
                return Err(format!("no layer is named {rest:?}"));
            }
            d.app.session.selection.set(found);
            d.settle();
        }
        "open" => {
            // The app writes the file it has open: never the caller's own.
            let from = std::path::Path::new(rest);
            // In a folder of its own: a file of a name opened before is another
            // document, not that one's tab.
            let folder = (1..)
                .map(|n| d.root.join(format!("opened-{n}")))
                .find(|folder| !folder.exists())
                .expect("a free number");
            let to = folder.join(from.file_name().ok_or("open PATH")?);
            std::fs::create_dir(&folder).map_err(|e| format!("{rest}: {e}"))?;
            std::fs::copy(from, &to).map_err(|e| format!("{rest}: {e}"))?;
            d.try_open(&to)?;
        }
        "theme" => {
            d.app.prefs.theme = match rest {
                "dark" => crate::prefs::ThemePref::Dark,
                "light" => crate::prefs::ThemePref::Light,
                _ => return Err("theme dark|light".into()),
            };
            d.settle();
        }
        "size" => {
            let [w, h] = numbers(rest)?[..] else {
                return Err("size W H".into());
            };
            d.screen = vec2(w, h);
            d.settle();
        }
        "wait" => {
            std::thread::sleep(Duration::from_secs_f32(number(rest)?.clamp(0.0, 60.0)));
            d.settle();
        }
        "command" => d.command(rest),
        "new" => d.try_new(),
        "tab" => {
            let back = match rest {
                "next" => false,
                "back" => true,
                _ => return Err("tab next|back".into()),
            };
            d.step_tab(back);
            d.wait_for_the_front();
        }
        "reopen" => {
            return Ok(match d.reopen()? {
                Reopen::Done => REOPENED.into(),
                Reopen::Held(why) => format!("{HELD}{why}"),
            });
        }
        "unwind" => d.unwind()?,
        "shot" => return shot(d, rest),
        _ => return Err(format!("no command {verb:?}\n{HELP}")),
    }
    Ok(String::new())
}

fn number(s: &str) -> Result<f32, String> {
    let n = s.trim().parse::<f32>();
    n.ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("{s:?} is no number"))
}

fn numbers(s: &str) -> Result<Vec<f32>, String> {
    s.split_whitespace().map(number).collect()
}

/// `X,Y` on the screen, or `@X,Y` in the page's own units.
fn point(d: &Driver, s: &str) -> Option<Pos2> {
    let pair = |s: &str| {
        let (x, y) = s.split_once(',')?;
        Some((number(x).ok()?, number(y).ok()?))
    };
    match s.strip_prefix('@') {
        Some(world) => {
            let (x, y) = pair(world)?;
            Some(d.on_canvas(Point::new(x.into(), y.into())))
        }
        None => pair(s).map(|(x, y)| pos2(x, y)),
    }
}

/// Where to press for `s`: `place`, refused for a control that is disabled.
fn target(d: &Driver, s: &str) -> Result<Pos2, String> {
    match place(d, s)? {
        (_, false) => Err(format!("{s:?} is disabled")),
        (at, true) => Ok(at),
    }
}

/// A point, or the control that shows `s`, and whether it is enabled: with ` #N`,
/// the Nth that does.
fn place(d: &Driver, s: &str) -> Result<(Pos2, bool), String> {
    if let Some(at) = point(d, s) {
        return Ok((at, true));
    }
    let nth = s
        .rsplit_once(" #")
        .and_then(|(name, n)| Some((name, n.parse::<usize>().ok()?)));
    let control = match nth {
        Some((name, n)) => d
            .seen()
            .named(name)
            .into_iter()
            .nth(n.saturating_sub(1))
            .ok_or_else(|| format!("fewer than {n} controls show {name:?}"))?,
        None => d.control(s)?,
    };
    Ok((control.at, control.enabled))
}

fn layers(d: &Driver) -> String {
    fn walk(d: &Driver, id: NodeId, depth: usize, out: &mut Vec<String>) {
        let session = &d.app.session;
        let Some(node) = session.doc.get(id) else {
            return;
        };
        let mark = match session.selection.ids().contains(&id) {
            true => "*",
            false => " ",
        };
        let kind = format!("{:?}", node.kind());
        let kind = kind.split([' ', '(', '{']).next().unwrap_or_default();
        let bounds = session.resolved.world_bounds(id);
        let bounds = bounds.map_or(String::new(), |b| {
            let round = |v: f64| (v * 100.0).round() / 100.0;
            let (x, y) = (round(b.x0), round(b.y0));
            format!("  {x},{y} {}x{}", round(b.width()), round(b.height()))
        });
        let indent = "  ".repeat(depth);
        out.push(format!("{mark} {indent}{} ({kind}){bounds}", node.name()));
        for child in node.children() {
            walk(d, *child, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(d, d.app.session.page, 0, &mut out);
    out.join("\n")
}

fn status(d: &Driver) -> String {
    let session = &d.app.session;
    let health = d.check_document().err().unwrap_or_else(|| "sound".into());
    format!(
        "{:?} · {} undo steps · {} · document {health}{}",
        session.status().text,
        session.history.done().count(),
        if session.is_dirty() {
            "unsaved"
        } else {
            "saved"
        },
        if d.closed {
            " · the window closed"
        } else {
            ""
        },
    )
}

#[cfg(windows)]
fn shot(d: &mut Driver, rest: &str) -> Result<String, String> {
    // The part's four numbers end the line, so the path may hold spaces.
    let words: Vec<&str> = rest.split(' ').collect();
    let part = words
        .len()
        .checked_sub(4)
        .filter(|at| *at > 0)
        .and_then(|at| Some((at, numbers(&words[at..].join(" ")).ok()?)));
    let mut picture = d.picture();
    let path = match &part {
        Some((at, n)) => {
            let n: Vec<u32> = n.iter().map(|v| v.max(0.0) as u32).collect();
            picture = image::imageops::crop_imm(&picture, n[0], n[1], n[2], n[3]).to_image();
            words[..*at].join(" ")
        }
        None => rest.to_owned(),
    };
    picture.save(&path).map_err(|e| format!("{path}: {e}"))?;
    Ok(format!("{path}: {}x{}", picture.width(), picture.height()))
}

#[cfg(not(windows))]
fn shot(_: &mut Driver, _: &str) -> Result<String, String> {
    Err("pictures are drawn on Windows alone".into())
}

/// A command is a fault when it leaves something wrong that nothing on screen says:
/// a tab behind whose file is not its document, a step gone back to that is not the
/// document it was, a save the file had changed under.
/// flip: `check_after` without `check_files` → fails at "behind"; without
/// `check_step` → at "the step".
#[test]
fn a_command_that_leaves_something_wrong_is_a_fault() {
    let rename = |d: &mut Driver| {
        let id = d.layers_named("Text 1")[0];
        let name = "Changed".to_owned();
        let op = mastik_core::Operation::SetName { id, name };
        let doc = &mut d.app.session.doc;
        doc.apply(&mastik_core::Transaction(vec![op])).unwrap();
    };
    let went = |d: &mut Driver, lines: &[&str]| {
        for line in lines {
            step(d, line).unwrap_or_else(|e| panic!("{line}: {e}"));
        }
    };

    let mut d = Driver::new("fault-file");
    went(&mut d, &["key R", "drag @20,20 @120,100", "key Ctrl+S"]);
    let path = d.app.session.path.clone().expect("filed");
    went(&mut d, &["new"]);
    let other = mastik_core::io::save(&d.app.session.doc).unwrap();
    std::fs::write(&path, other).unwrap();
    let fault = step(&mut d, "wait 0").expect_err("behind");
    assert!(fault.contains("reading a saved file"), "{fault}");

    let mut d = Driver::new("fault-step");
    went(&mut d, &["key R", "drag @20,20 @120,100", "key Ctrl+D"]);
    rename(&mut d);
    let fault = step(&mut d, "key Ctrl+Z").expect_err("the step");
    assert!(fault.contains("going back to a step"), "{fault}");

    let mut d = Driver::new("fault-save");
    went(&mut d, &["key Ctrl+S", "key R", "drag @20,20 @120,100"]);
    let path = d.app.session.path.clone().expect("filed");
    let mut theirs = std::fs::read(&path).unwrap();
    theirs.push(b'\n');
    std::fs::write(&path, theirs).unwrap();
    let fault = step(&mut d, "reopen").expect_err("the save");
    assert!(fault.contains("changed under"), "{fault}");
}

/// The commands reach the app: a layer drawn, sized and named in the tree, and a
/// command that cannot be carried out says why, a disabled control's among them.
/// flip: `target` passing a disabled control → fails at the click; `try_fill` not
/// reading `enabled` → at what the refusal says.
#[test]
fn commands_drive_the_app() {
    let mut d = Driver::new("commands");
    for line in ["key R", "drag @20,20 @120,100", "fill W = 140"] {
        assert_eq!(run(&mut d, line), Ok(String::new()), "{line}");
    }
    let tree = run(&mut d, "layers").unwrap();
    let drawn = tree.lines().find(|l| l.starts_with('*'));
    let drawn = drawn.unwrap_or_else(|| panic!("the drawn layer is selected:\n{tree}"));
    assert!(drawn.ends_with("20,20 140x80"), "{drawn}");
    assert!(run(&mut d, "status").unwrap().contains("2 undo steps"));
    for (line, why) in [
        ("click No such button", "no control shows"),
        ("fill No such label = 1", "no field is labelled"),
        ("key Ctrl+Nope", "is no key"),
        ("dance", "no command"),
    ] {
        let refused = run(&mut d, line).expect_err(line);
        assert!(refused.contains(why), "{line}: {refused}");
    }

    // A path's points with none picked, whose X and Y wait for one.
    super::draw_a_path(&mut d);
    d.key("Enter");
    let before = d.bytes();
    let refused = run(&mut d, "fill X = 5").expect_err("a disabled field");
    assert!(refused.contains("is disabled"), "{refused}");
    let seen = d.seen();
    let mut names = seen.controls.iter().map(|c| c.name());
    let dead = |name: &String| !name.is_empty() && seen.named(name).iter().all(|c| !c.enabled);
    let name = names.find(dead).expect("a disabled control");
    let line = format!("click {name} #1");
    let refused = run(&mut d, &line).expect_err(&line);
    assert!(refused.contains("is disabled"), "{line}: {refused}");
    assert!(d.bytes() == before && d.app.session.selection.single().is_some());
}

/// `open` shows a file as it is now, whatever was opened under its name before,
/// and gives the app's reason for one it will not open.
/// flip: `open` copying to `root` itself → fails at "the second".
#[test]
fn a_file_opened_again_is_read_again() {
    let mut d = Driver::new("open");
    let from = std::env::temp_dir().join(format!("mastik-drive-open-{}", std::process::id()));
    std::fs::create_dir_all(&from).unwrap();
    let file = from.join("card.mastik");
    let open = format!("open {}", file.display());
    let layers = |d: &Driver| d.layers_named("Rectangle 2").len();

    std::fs::write(&file, d.bytes()).unwrap();
    assert_eq!(run(&mut d, &open), Ok(String::new()));
    assert_eq!(layers(&d), 0, "the first");
    for line in ["key R", "drag @20,20 @120,100"] {
        run(&mut d, line).unwrap();
    }
    std::fs::write(&file, d.bytes()).unwrap();
    d.key("Ctrl+Z");
    assert_eq!(run(&mut d, &open), Ok(String::new()));
    assert_eq!(layers(&d), 1, "the second");

    std::fs::write(&file, "no document").unwrap();
    let refused = run(&mut d, &open).expect_err("not a document");
    assert!(!refused.is_empty() && layers(&d) == 1, "{refused}");
    println!("{refused}");
    let _ = std::fs::remove_dir_all(&from);
}
