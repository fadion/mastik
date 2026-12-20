//! `mastik-cli` — the console twin of `mastik` (§15 D953).
//!
//! **Shipped on Windows only, as `mastik.com` beside `mastik.exe`.** A release
//! `mastik.exe` is a GUI-subsystem binary, so launching the app opens no console —
//! and, by the same token, `mastik export …` typed at a prompt has nowhere to
//! print and the prompt returns at once. This is a console-subsystem binary that
//! runs the `mastik` beside it with the same arguments and **its own standard
//! handles**, which the child inherits and writes to, then exits with the child's
//! status. `PATHEXT` lists `.COM` before `.EXE`, so a bare `mastik` at a prompt
//! resolves to this one while shortcuts, the Start menu and Explorer keep
//! launching the window. It is an ordinary PE file: the extension is the whole
//! mechanism, the trick `devenv.com` has used for years.
//!
//! **One decision of its own**: whether the command line opens the window
//! ([`opens_the_window`], over the parser's own `names_a_document`). The window
//! is started and left: the prompt comes back, and closing the terminal does not
//! end it. Built on every platform so that it never breaks unnoticed; on Linux
//! and macOS `mastik` has a console already and this is not shipped.
//!
//! **Any other command it supervises as a console program's own process would
//! be**: the child's exit code passes through whole ([`exit_code`]), and the
//! child is ended with this process ([`tie_to_this_process`]).
#![deny(rustdoc::broken_intra_doc_links, rustdoc::invalid_html_tags)]

use std::process::Command;

#[cfg(windows)]
#[path = "../platform/kill_on_exit.rs"]
mod kill_on_exit;

#[path = "../cli/document_arg.rs"]
mod document_arg;

fn main() {
    let app = match std::env::current_exe() {
        Ok(me) => me.with_file_name(if cfg!(windows) {
            "mastik.exe"
        } else {
            "mastik"
        }),
        Err(e) => {
            eprintln!("mastik: cannot find the mastik binary beside this one: {e}");
            std::process::exit(LAUNCH_FAILED);
        }
    };
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let mut child = match Command::new(&app).args(&args).spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("mastik: cannot run {}: {e}", app.display());
            std::process::exit(LAUNCH_FAILED);
        }
    };
    // The window is not this prompt's to hold, nor to end: closing the terminal
    // would kill it with no chance to save, and the updater it starts on quit.
    let texts: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if opens_the_window(&texts) {
        std::process::exit(0);
    }
    tie_to_this_process(&child);
    match child.wait() {
        Ok(status) => std::process::exit(exit_code(status.code())),
        Err(e) => {
            eprintln!("mastik: lost {}: {e}", app.display());
            std::process::exit(LAUNCH_FAILED);
        }
    }
}

/// The code for a command that could not run at all: 2, as the CLI's own
/// refusals use, since `diff`, `merge` and `check` read 1 as an answer (the
/// documents differ, a conflict, a document failed).
const LAUNCH_FAILED: i32 = 2;

/// Whether `mastik` reads `args` as opening the window: nothing, `gui` with at
/// most a document, or a document alone; a help flag anywhere prints instead.
fn opens_the_window(args: &[String]) -> bool {
    match args {
        [] => true,
        [gui] => gui == "gui" || document_arg::names_a_document(gui),
        [gui, file] => gui == "gui" && document_arg::names_a_document(file),
        _ => false,
    }
}

/// The code to exit with for a child that exited with `code`.
///
/// 🚨 **Passed through whole, never squeezed into a byte**. This read
/// `code.clamp(0, 255) as u8`, and a crashed Windows process exits with its
/// NTSTATUS — `0xC0000005` is `-1073741819` as an `i32` — which the clamp
/// turned into **0**: a script running `mastik export` read success from an
/// access violation. `std::process::exit` takes the whole `i32` and Windows
/// keeps all 32 bits; on Unix the child's code is already a byte.
///
/// `None` — a Unix child ended by a signal — is a failure, `1`.
fn exit_code(code: Option<i32>) -> i32 {
    code.unwrap_or(1)
}

/// End the child when this process ends, however it ends.
///
/// **Ctrl+C at the prompt reaches this process and not the child**: a
/// GUI-subsystem `mastik.exe` has no console to be sent the event, so before
/// this the prompt came back while a cancelled `mastik export --all` went on
/// writing files behind it. A job object with *kill on job close* is the
/// Windows mechanism for exactly this: the job's last handle is this
/// process's, the kernel closes it when this process ends — Ctrl+C, the
/// console closed, a kill — and the child goes with it.
///
/// ⚠️ **Assigned after the spawn**, so a child that ends in the first instant
/// is never in the job, which costs nothing. Spawning it suspended would close
/// that gap and needs the main thread's handle, which `std` does not give.
/// Failure is silent: the child runs as it did before.
///
/// **Measured, with a control**: a copy of `ping.exe` named `mastik.exe` beside
/// a debug `mastik-cli.exe`, running `-n 30`, and the twin killed with
/// `Stop-Process -Force` 1.5 s in. With this function the child had ended
/// within 0.8 s; with the `AssignProcessToJobObject` call removed it was still
/// running. A real console's Ctrl+C was not driven.
#[cfg(windows)]
fn tie_to_this_process(child: &std::process::Child) {
    // The job handle is deliberately never closed, since its closing at process
    // exit is the whole mechanism.
    if let Some(job) = kill_on_exit::tie(child) {
        job.leak();
    }
}

/// Off Windows a terminal's Ctrl+C reaches the whole foreground process group,
/// the child included, and this binary is not shipped there anyway.
#[cfg(not(windows))]
fn tie_to_this_process(_child: &std::process::Child) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crash's status is a failure, not a success.
    ///
    /// **Flip-check, run**: the old `code.clamp(0, 255)` fails on the access
    /// violation with 0 — the reported symptom, a crash read as success.
    #[test]
    fn a_crashed_childs_status_is_not_success() {
        assert_eq!(exit_code(Some(0)), 0);
        assert_eq!(exit_code(Some(2)), 2, "a refused command line keeps its 2");
        let access_violation = 0xC000_0005_u32 as i32;
        assert_eq!(exit_code(Some(access_violation)), access_violation);
        assert_ne!(exit_code(Some(access_violation)), 0);
        assert_eq!(exit_code(None), 1, "a signal is a failure");
    }

    /// The window's command lines are left to run; every other is supervised.
    /// flip: `opens_the_window` answering false → fails at the bare launch.
    #[test]
    fn only_the_windows_command_lines_are_let_go() {
        let of = |args: &[&str]| {
            opens_the_window(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
        };
        assert!(of(&[]), "a bare launch");
        assert!(of(&["gui"]));
        assert!(of(&["design.mastik"]));
        assert!(of(&["gui", "design.mastik"]));
        assert!(!of(&["export", "design.mastik", "--png"]));
        assert!(!of(&["design.mastik", "--help"]), "help prints");
        assert!(!of(&["gui", "--help"]));
        assert!(!of(&["serve"]));
    }

    /// A subcommand's name is never a document, even beside a file of that name.
    /// flip: `names_a_document_in` without its subcommand check → fails at "serve".
    #[test]
    fn a_subcommand_beside_a_file_of_its_name_is_not_a_document() {
        let dir = std::env::temp_dir().join(format!("mastik-twin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("serve"), b"").unwrap();
        std::fs::write(dir.join("notes"), b"").unwrap();
        let named = |arg: &str| document_arg::names_a_document_in(arg, &dir);
        let (notes, serve) = (named("notes"), named("serve"));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(notes, "fixture: an existing file names a document");
        assert!(!serve, "serve");
    }
}
