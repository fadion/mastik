//! mastik — the `mastik` binary (§9).
//!
//! Subcommands — fenced, because rustdoc reads a bare usage line as markup
//! (`[gui]` as an intra-doc link, `<file>` as an unclosed HTML tag):
//!
//! ```text
//! mastik [gui]                    launch the GUI shell (default)
//! mastik --help | help <command> | --version
//!                                the commands, what one takes, the version
//! mastik export <file> [--svg|--pdf|--png|--jpeg|--webp|--json|--html|--react|--vue
//!            |--penpot|--sketch] [-o out]
//!            [--outlines] [--animated] [--frames] [--scale <n> | --width <px> | --height <px>]
//!            [--quality <1-100>] [--page <name|n>] [--layer <name|id>]...
//!                                render a page, or some of its layers, with no
//!                                GPU and no window, by default the first page
//!                                that is not a draft; the three sizes are the
//!                                rasters' only, and one at a time;
//!                                --outlines sets an SVG's or a PDF's text as
//!                                paths;
//!                                --animated writes an SVG that plays its timelines;
//!                                --pdf --frames writes a page per
//!                                top-level frame;
//!                                --html writes a zip of HTML and CSS,
//!                                --react and --vue a zip of components;
//!                                --json describes every page;
//!                                --penpot and --sketch write every page as a
//!                                Penpot or Sketch file
//! mastik export <file> --all [--scale-override <2x|512w|512h>] [--folders]
//!            [--page <name|n>] [-o dir]
//!                                run the document's own export settings (§7) on
//!                                every page that is not a draft, or on one page,
//!                                optionally forcing every row to one size
//! mastik render <file> --component <name> --data <rows.csv> [--name-by <column>]
//!            [--png|--svg] [--scale <n> | --width <px> | --height <px>] [-o dir]
//!                                the component once per CSV row, each column
//!                                feeding the property of its name (cli::render)
//! mastik render <file> --all-modes [--page <name|n>] [--png|--svg] [size] [-o dir]
//!                                every visible top-level frame once per mode
//! mastik diff <a> <b> [--json]    what changed from document a to b, by layer;
//!                                exit 0 when nothing did, 1 when something did,
//!                                2 when either cannot be read
//! mastik check contrast|code|review|health|layout <file>... [--page <name|n>] [--json]
//!                                contrast: every text layer (and small shape,
//!                                --non-text) against what is drawn behind it,
//!                                --aaa or --apca; code: the page's HTML export
//!                                held to the canvas in a headless browser;
//!                                review: the MCP's `review`; health: System
//!                                health, --min <percent>; layout: the MCP's
//!                                `check_layout`. Each document is reported in
//!                                turn; exit 0 all pass, 1 one fails, 2 one is
//!                                unreadable (or no browser)
//! mastik merge <base> <ours> <theirs> [-o out]
//!                                three-way merge, written over ours unless -o;
//!                                exit 0 clean, 1 with conflicts (ours kept at
//!                                each), 2 when a file cannot be read; git's
//!                                merge driver: `mastik merge %O %A %B`
//! mastik tokens export <file> [--mode <name>] [-o out.json]
//!                                variables and styles as DTCG tokens.json,
//!                                the default mode's values unless --mode
//! mastik tokens import <file> <tokens.json> [--collection <name>] [--removals] [-o out]
//!                                apply a tokens.json once, written over the
//!                                document unless -o
//! mastik serve                    headless: documents behind the MCP endpoint (§8.2)
//! mastik mcp-proxy [--client <key>] [--document <path>]
//!                                the MCP server an agent harness configures
//!                                (§8.1); a key (else MASTIK_MCP_CLIENT) keeps
//!                                the client's document and revisions across
//!                                its processes, a document is used from the start
//! ```
//!
//! `mastik reader` is left out above: it is the app's own child, reading another
//! tool's file off standard input (`reader`).
//!
//! `export` runs on `mastik-core` and the CPU renderer alone, so it works with no
//! display or graphics driver, and so does `serve`.
//!
//! The rustdoc gate and the lint it allows are explained in `mastik_core`'s crate doc.
//!
//! A GUI-subsystem binary on Windows in a release build, so a launch from the
//! Start menu or Explorer opens no console. `mastik export …` typed at a prompt is
//! reached through the console twin `mastik-cli` (shipped as `mastik.com`, which
//! `PATHEXT` prefers over the `.exe`), which runs this binary with its own
//! standard handles. A debug build keeps the console, where `eprintln!` is read.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![deny(rustdoc::broken_intra_doc_links, rustdoc::invalid_html_tags)]
#![allow(rustdoc::private_intra_doc_links)]
// `Duration - Duration` panics on underflow in release too. Production only: the
// tests back-date an `Instant` by subtraction on purpose.
#![cfg_attr(not(test), deny(clippy::unchecked_time_subtraction))]

mod again;
mod app;
mod apply_brush;
mod assets;
mod assistant;
mod atomic;
mod batch_rename;
mod blend;
mod canvas;
mod cheatsheet;
mod clean_up_box;
mod cleanup;
mod cli;
mod colour_review;
mod colour_text;
mod combs;
mod command;
mod compare;
mod contrast;
#[cfg(test)]
mod control_audit;
mod cursor;
mod data;
mod distort;
mod export;
mod eyedropper;
mod fill_box;
mod find;
mod fonts;
mod gradient;
mod grid;
mod import;
mod infra;
mod input;
mod job;
mod kits;
mod knife;
mod lasso;
mod loose_spacing;
mod shape_handles;
mod system_health;
// No blanket `dead_code` allow here: the plain build is the gate that catches an
// unwired item. `store::versions` (test-only callers) carries its own allow.
mod gesture;
mod library;
mod logging;
mod machine_dir;
mod mcp;
mod measure;
mod menu;
mod mesh_handles;
mod meter;
mod minimap;
mod mirror;
mod motion;
mod navigate;
mod net;
mod overlays;
mod pages;
mod palette;
mod panels;
mod path_bar;
mod pencil;
mod phone;
mod pictures;
mod pixel_fit;
mod platform;
mod player;
mod prefs;
mod present;
mod private;
mod prototype_export;
mod rail;
mod reader;
mod repeat;
mod retouch;
mod rulers;
mod scripts;
mod session;
mod settings;
mod shape_builder;
mod size_preview;
mod slice;
mod snap;
mod spacing;
mod spell;
mod tabs;
mod theme;
mod thumbs;
mod tokens_import;
mod tools;
mod trace;
mod ui;
mod version_diffs;
mod versions;
mod view;
mod vision;
mod warp;
mod width_handles;

// Temporary: the old top-level paths of the modules moved into directories.
#[cfg(windows)]
pub(crate) use platform::file_type;
#[cfg(target_os = "macos")]
pub(crate) use platform::{open_event, quit, traffic_lights};
pub(crate) use platform::{
    chrome, instances, keychain, kill_on_exit, one_window, opens, update,
};

use cli::doc::{diff_files, parse_diff, parse_merge, run_merge};
use cli::export::{EXPORT_USAGE, OneOff, parse_export, run_export, run_export_all};
use cli::tokens::{TOKENS_USAGE, parse_tokens, run_tokens_export, run_tokens_import};
use mastik_core::ExportScale;

#[derive(Debug, PartialEq)]
enum Command {
    /// The window, opening `open` when the command line named a document
    /// (`mastik file.mastik`, which is also what a double-click runs).
    Gui { open: Option<std::path::PathBuf> },
    /// Host documents with no window, behind the MCP endpoint (§8.2).
    Serve,
    /// `--help`, `help <command>`, a command's `--help` or `--version`: the text
    /// to print on stdout, exiting 0.
    Help(String),
    /// A one-off export of a page, or of some of its layers, in one format.
    Export(OneOff),
    /// Run the document's own export settings (§7) — every layer that carries any,
    /// at the formats and sizes the file says, into a folder.
    ///
    /// Goes through the same `mastik_export::plan` as the panel's button, so a build
    /// script gets the bytes a designer would get by clicking.
    ExportAll {
        file: String,
        out: Option<String>,
        folders: bool,
        /// `--scale-override`: force every spec in the file to this size. The
        /// document still decides which layers export and at what formats.
        scale_override: Option<ExportScale>,
        /// `--page`: run only this page's settings, draft or not.
        page: Option<String>,
    },
    /// `mastik render`: a component once per CSV row, or every frame once per mode.
    Render(cli::render::Render),
    /// Compare two documents (`mastik_core::diff`), `a` the earlier.
    Diff { a: String, b: String, json: bool },
    /// `mastik check`: contrast, code, review, health or layout, over one
    /// document or several.
    Check(cli::check::Check),
    /// Three-way merge of a document (`mastik_core::merge`), the result written to
    /// `out`, by default over `ours` as git's merge driver expects.
    Merge {
        base: String,
        ours: String,
        theirs: String,
        out: Option<String>,
    },
    /// `mastik run`: a Luau script or a JSON batch, as the MCP runs them, applied
    /// to a document or a new one and written to `-o`.
    Run(cli::run::Run),
    /// `mastik inspect`: one of the MCP's reads of a document, as JSON.
    Inspect(cli::inspect::Inspect),
    /// `mastik kit update`: the kits' waiting updates taken into each document.
    KitUpdate(cli::kit::Update),
    /// Write the document's variables and styles as DTCG `tokens.json`
    /// (`mastik_export::dtcg`), `mode` naming the mode whose values are `$value`.
    TokensExport {
        file: String,
        mode: Option<String>,
        out: Option<String>,
    },
    /// Apply a DTCG `tokens.json` to the document once, every row *Import
    /// tokens* starts ticked, written over `file` unless `out` names another.
    TokensImport {
        file: String,
        tokens: String,
        /// Where the file's tokens that name no collection land; the first else.
        collection: Option<String>,
        /// Also remove what the document has and the file does not.
        removals: bool,
        out: Option<String>,
    },
    /// `mastik mcp-proxy`, with the client key the host keeps its state under,
    /// a document to use from the first call, and whether to list every tool
    /// rather than the core set.
    McpProxy {
        client: Option<String>,
        document: Option<String>,
        all_tools: bool,
    },
}

/// Whether `args` are a launch Velopack's startup hook must see: the GUI's
/// (nothing, `gui`, or a document to open) and Velopack's own `--veloapp-*`
/// re-invocations — an allowlist on the first argument, since the re-invocations
/// carry arguments too.
///
/// It lists what reaches the hook, not what avoids it, so `mastik --version` never
/// reaches it, nor does a mistyped `mastik exprot …`, which `parse` refuses with
/// exit 2.
fn hook_runs(args: &[String]) -> bool {
    match args.first() {
        None => true,
        Some(first) => {
            first == "gui"
                || first.to_ascii_lowercase().starts_with("--veloapp-")
                || names_a_document(first)
        }
    }
}

/// Whether a first argument is a document to open rather than a subcommand: a
/// `.mastik` name, or any file that exists. Anything else stays "unknown command",
/// so a typo of `export` is refused, not opened.
fn names_a_document(arg: &str) -> bool {
    let path = std::path::Path::new(arg);
    !arg.starts_with('-')
        && (path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mastik"))
            || path.is_file())
}

/// The command line as strings, or the refusal for one that is not Unicode.
///
/// Not `std::env::args`, which panics on such an argument (a Latin-1-named file
/// on Linux): it is refused with `parse`'s exit 2 and a sentence instead. Taking
/// the path through would mean `OsString` all the way down the export path.
fn unicode_args(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Vec<String>, String> {
    args.map(|a| {
        a.into_string().map_err(|bad| {
            format!(
                "mastik: an argument is not valid Unicode: {}",
                bad.to_string_lossy()
            )
        })
    })
    .collect()
}

const DIFF_USAGE: &str = "usage: mastik diff <a.mastik> <b.mastik> [--json]";
const MERGE_USAGE: &str =
    "usage: mastik merge <base.mastik> <ours.mastik> <theirs.mastik> [-o <out.mastik>]";
const MCP_PROXY_USAGE: &str =
    "usage: mastik mcp-proxy [--client <key>] [--document <path>] [--tools core|all]";
const SERVE_USAGE: &str = "usage: mastik serve (an agent picks documents with use_document)";
const GUI_USAGE: &str = "usage: mastik [gui] [<file.mastik>]";

/// `mastik --help`: what the binary is and every command it takes, in the order
/// a build script is likeliest to want them.
const OVERVIEW: &str =
    "Mastik, a 2D design tool. With no command, or a .mastik file, it opens the window.

usage: mastik [<file.mastik>]
       mastik <command> [arguments]

commands:
  export     a page or some layers to a file, or the document's own export settings
  render     a component once per CSV row, or every frame once per mode
  check      contrast, code, review, health or layout checks, for CI
  inspect    a document's outline, context, components, variables, styles, tables or prototype, as JSON
  diff       what changed from one document to another
  merge      a three-way merge, as git's merge driver
  tokens     DTCG design tokens out of a document, or into one
  kit        the kits' waiting updates, taken into documents
  run        a Luau script or a JSON batch, applied to a document
  serve      documents behind the MCP endpoint, with no window
  mcp-proxy  the MCP server an agent harness configures
  gui        the window

`mastik help <command>` shows what a command takes; `mastik --version` the version.";

/// The commands `OVERVIEW` lists, each with what it takes.
const COMMANDS: [(&str, &str); 12] = [
    ("export", EXPORT_USAGE),
    ("render", cli::render::USAGE),
    ("check", cli::check::USAGE),
    ("inspect", cli::inspect::USAGE),
    ("diff", DIFF_USAGE),
    ("merge", MERGE_USAGE),
    ("tokens", TOKENS_USAGE),
    ("kit", cli::kit::USAGE),
    ("run", cli::run::USAGE),
    ("serve", SERVE_USAGE),
    ("mcp-proxy", MCP_PROXY_USAGE),
    ("gui", GUI_USAGE),
];

/// What a command takes, `None` for one that does not exist.
fn usage_of(command: &str) -> Option<&'static str> {
    COMMANDS
        .iter()
        .find(|(name, _)| *name == command)
        .map(|(_, usage)| *usage)
}

fn parse(args: &[String]) -> Result<Command, String> {
    let help = |a: &String| a == "--help" || a == "-h";
    // `mastik <command> … --help` anywhere after a command shows that command.
    if let Some(usage) = args.first().and_then(|c| usage_of(c))
        && args[1..].iter().any(help)
    {
        return Ok(Command::Help(usage.to_string()));
    }
    match args.first().map(String::as_str) {
        // `--help export` is `help export`.
        Some("help" | "--help" | "-h") => match args.get(1..) {
            Some([]) | None => Ok(Command::Help(OVERVIEW.to_string())),
            Some([command]) => usage_of(command)
                .map(|u| Command::Help(u.to_string()))
                .ok_or_else(|| format!("no command {command}; `mastik --help` lists them")),
            Some(_) => Err("usage: mastik help <command>".to_string()),
        },
        Some("--version" | "-V" | "version") if args.len() == 1 => Ok(Command::Help(format!(
            "mastik {}",
            env!("CARGO_PKG_VERSION")
        ))),
        None => Ok(Command::Gui { open: None }),
        Some("gui") => match &args[1..] {
            [] => Ok(Command::Gui { open: None }),
            [file] if names_a_document(file) => open_in_window(file),
            _ => Err(GUI_USAGE.to_string()),
        },
        Some("serve") if args.len() == 1 => Ok(Command::Serve),
        Some("serve") => Err(SERVE_USAGE.to_string()),
        Some("export") => parse_export(&args[1..]),
        Some("render") => cli::render::parse(&args[1..]).map(Command::Render),
        Some("diff") => parse_diff(&args[1..]),
        Some("tokens") => parse_tokens(&args[1..]),
        Some("kit") => cli::kit::parse(&args[1..]).map(Command::KitUpdate),
        Some("inspect") => cli::inspect::parse(&args[1..]).map(Command::Inspect),
        Some("merge") => parse_merge(&args[1..]),
        Some("check") => cli::check::parse(&args[1..]).map(Command::Check),
        Some("run") => cli::run::parse(&args[1..]).map(Command::Run),
        Some("mcp-proxy") => parse_mcp_proxy(&args[1..]),
        Some(file) if names_a_document(file) => match args.get(1) {
            Some(extra) if help(extra) => Ok(Command::Help(GUI_USAGE.to_string())),
            Some(extra) => Err(format!("mastik {file}: unexpected argument {extra}")),
            None => open_in_window(file),
        },
        Some(other) => Err(format!(
            "unknown command: {other}; `mastik --help` lists them"
        )),
    }
}

/// The window, opening `file`. Absolute, so the session's save path and
/// `prefs.last_document` survive a different working directory next launch.
fn open_in_window(file: &str) -> Result<Command, String> {
    Ok(Command::Gui {
        open: Some(std::path::absolute(file).map_err(|e| format!("mastik {file}: {e}"))?),
    })
}

/// `mastik mcp-proxy [--client <key>] [--document <path>]`; the key falls back to
/// `MASTIK_MCP_CLIENT`.
fn parse_mcp_proxy(args: &[String]) -> Result<Command, String> {
    const USAGE: &str = MCP_PROXY_USAGE;
    let (mut client, mut document, mut tools) = (None, None, None);
    let mut i = 0;
    while i < args.len() {
        let slot = match args[i].as_str() {
            "--client" => &mut client,
            "--document" => &mut document,
            "--tools" => &mut tools,
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        };
        let value = args
            .get(i + 1)
            .filter(|v| !v.starts_with("--"))
            .ok_or_else(|| format!("{} wants a value\n{USAGE}", args[i]))?;
        *slot = Some(value.clone());
        i += 2;
    }
    let client = client.or_else(|| {
        std::env::var("MASTIK_MCP_CLIENT")
            .ok()
            .filter(|k| !k.trim().is_empty())
    });
    let all_tools = match tools.as_deref() {
        None | Some("core") => false,
        Some("all") => true,
        Some(other) => return Err(format!("--tools is core or all, not {other}\n{USAGE}")),
    };
    Ok(Command::McpProxy {
        client,
        document,
        all_tools,
    })
}

fn main() {
    let args = match unicode_args(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(2);
        }
    };
    // The app's own reading child: no hook, no instance count, no logging.
    if args.first().map(String::as_str) == Some(reader::SUBCOMMAND) {
        std::process::exit(reader::serve());
    }
    // Velopack's hook, before anything else in a GUI launch. The installer and
    // updater re-run this binary with `--veloapp-*`; `run` services the flag and
    // ends the process, so it must precede `parse`, which would refuse the flag.
    // With no such flag it returns at once.
    //
    // It applies nothing at startup: Velopack's default would apply a staged
    // update and stop every running Mastik, killing a dirty window with no
    // question. An update applies only through the chip, once nothing else is
    // running (`update::Updater::on_exit`). Other command lines skip it, see
    // `hook_runs`.
    //
    // On Windows the install and update hooks also register the `.mastik` file type
    // (the update re-registers installs that predate it), and uninstall removes it.
    if hook_runs(&args) {
        logging::init();
        let mut hooks = velopack::VelopackApp::build().set_auto_apply_on_startup(false);
        #[cfg(windows)]
        {
            hooks = hooks
                .on_after_install_fast_callback(|_| file_type::register())
                .on_after_update_fast_callback(|_| file_type::register())
                .on_before_uninstall_fast_callback(|_| file_type::unregister());
        }
        hooks.run();
    }
    // Counted by any other Mastik's updater before it applies — the GUI and a
    // headless export alike, since the updater stops both.
    instances::register();
    let parsed = parse(&args);
    // An assistant's harness runs marked; its MCP server is `mcp-proxy`, which
    // reaches only the window, and nothing else is its to run. A speed bump, not
    // a boundary: the window's grants hold the level.
    if std::env::var_os(mastik_ai::AGENT_CHILD_ENV).is_some()
        && !matches!(parsed, Ok(Command::McpProxy { .. }))
    {
        eprintln!("mastik: refused inside an assistant's agent; only `mcp-proxy` runs there");
        std::process::exit(2);
    }
    let result = match parsed {
        Ok(Command::Gui { open }) => match one_window::claim(open.as_deref()) {
            one_window::Claim::Window => {
                run_gui(open).map_err(|e| format!("mastik gui failed: {e}"))
            }
            one_window::Claim::Forwarded => {
                log::info!(target: "mastik", "handed to the running window: {open:?}");
                Ok(())
            }
            one_window::Claim::Unanswered => {
                let why = "Mastik is already running but did not answer. Close it and try again.";
                rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Warning)
                    .set_title("Mastik")
                    .set_description(why)
                    .set_buttons(rfd::MessageButtons::Ok)
                    .show();
                Err(why.to_owned())
            }
        },
        Ok(Command::Export(e)) => run_export(&e),
        Ok(Command::ExportAll {
            file,
            out,
            folders,
            scale_override,
            page,
        }) => run_export_all(
            &file,
            out.as_deref(),
            folders,
            scale_override,
            page.as_deref(),
        ),
        Ok(Command::Render(r)) => cli::render::run(&r),
        // `diff`'s own exit codes: 1 is "they differ", so a failure is 2.
        Ok(Command::Diff { a, b, json }) => match diff_files(&a, &b, json) {
            Ok((report, differs)) => {
                print!("{report}");
                let _ = std::io::Write::flush(&mut std::io::stdout());
                std::process::exit(i32::from(differs));
            }
            Err(msg) => {
                eprintln!("{msg}");
                std::process::exit(2);
            }
        },
        // `diff`'s codes: 1 is "a document fails", so an unreadable one is 2.
        Ok(Command::Check(check)) => std::process::exit(cli::check::run(&check)),
        Ok(Command::KitUpdate(update)) => std::process::exit(cli::kit::run(&update)),
        Ok(Command::Inspect(inspect)) => cli::inspect::run(&inspect).map(|text| println!("{text}")),
        Ok(Command::Run(run)) => cli::run::run(&run).map(|(lines, said)| {
            for line in lines {
                println!("{line}");
            }
            eprintln!("{said}");
        }),
        // `diff`'s codes: 1 is "conflicts", so a failure is 2.
        Ok(Command::Merge {
            base,
            ours,
            theirs,
            out,
        }) => match run_merge(&base, &ours, &theirs, out.as_deref()) {
            Ok(clean) => std::process::exit(i32::from(!clean)),
            Err(msg) => {
                eprintln!("{msg}");
                std::process::exit(2);
            }
        },
        Ok(Command::TokensExport { file, mode, out }) => {
            run_tokens_export(&file, mode.as_deref(), out.as_deref())
        }
        Ok(Command::TokensImport {
            file,
            tokens,
            collection,
            removals,
            out,
        }) => run_tokens_import(
            &file,
            &tokens,
            collection.as_deref(),
            removals,
            out.as_deref(),
        )
        .map(|line| println!("{line}")),
        Ok(Command::Serve) => mcp::serve::run(),
        Ok(Command::Help(text)) => {
            println!("{text}");
            Ok(())
        }
        Ok(Command::McpProxy {
            client,
            document,
            all_tools,
        }) => mcp::proxy::run(client, document, all_tools),
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(2);
        }
    };
    if let Err(msg) = result {
        eprintln!("{msg}");
        std::process::exit(1);
    }
}

/// The running window's icon — taskbar button, Alt-Tab, and on macOS the Dock.
///
/// Distinct from the icon on `mastik.exe`, which `build.rs` compiles into the
/// resource table as a multi-size `.ico`: winit registers its window class with
/// `hIcon: 0` rather than falling back to the executable's, so each covers
/// surfaces the other does not.
///
/// One size is chosen, since `WM_SETICON` gets the same pixels for `ICON_BIG` and
/// `ICON_SMALL`. `icons/icon.png` is 512 so it has something left to give at any
/// display scaling; the 16px copies are a downscale done by the OS. (The 1024 is
/// for the macOS `.icns` alone, and the 64 is the top bar's mark.)
fn window_icon() -> eframe::egui::IconData {
    static PNG: &[u8] = include_bytes!("../../../icons/icon.png");
    // Compiled in, so this works on every run or on none; the test below holds
    // the "every" end.
    eframe::icon_data::from_png_bytes(PNG).expect("the bundled window icon is not a valid PNG")
}

fn run_gui(open: Option<std::path::PathBuf>) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        // The system's title bar off, or transparent on macOS, with the app
        // drawing what the host leaves to it (`chrome`).
        viewport: chrome::Chrome::current().viewport(
            eframe::egui::ViewportBuilder::default()
                .with_inner_size([1200.0, 800.0])
                .with_title("Mastik")
                .with_icon(window_icon()),
        ),
        // The window's last size, position and maximized state, beside
        // `prefs.json`; with no file yet, the size above.
        persistence_path: dirs::config_dir().map(|d| d.join("mastik").join("window.ron")),
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    open_event::install();
    eframe::run_native(
        "Mastik",
        options,
        Box::new(|cc| {
            // A quit becomes the window's close request, so unsaved work is asked about.
            #[cfg(target_os = "macos")]
            quit::install(&cc.egui_ctx);
            // A launch by the OS's open event has queued its files by now, as AppKit
            // delivers it before the window is made, and so has a later launch that
            // came while the window was being made; the first opens as
            // `mastik <file>` does, and a frame takes the rest.
            opens::wake_with(&cc.egui_ctx);
            let open = open.or_else(opens::take_first);
            Ok(Box::new(app::MastikApp::new(cc, open)))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `mcp-proxy` takes `--client`, `--document` and `--tools core|all`, each
    /// with a value, and nothing else.
    #[test]
    fn mcp_proxy_takes_a_client_and_a_document() {
        let args = |s: &[&str]| s.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse(&args(&[
                "mcp-proxy",
                "--client",
                "chat-1",
                "--document",
                "site"
            ])),
            Ok(Command::McpProxy {
                client: Some("chat-1".into()),
                document: Some("site".into()),
                all_tools: false,
            })
        );
        assert_eq!(
            parse(&args(&["mcp-proxy", "--tools", "all"])),
            Ok(Command::McpProxy {
                client: None,
                document: None,
                all_tools: true,
            })
        );
        assert!(parse(&args(&["mcp-proxy", "--tools", "some"])).is_err());
        assert!(parse(&args(&["mcp-proxy", "--client"])).is_err());
        assert!(parse(&args(&["mcp-proxy", "--port", "1"])).is_err());
    }

    /// `--help` and `help` list the commands, `help <command>` and a command's own
    /// `--help` show what it takes (the usage its refusals print), and `--version`
    /// names the version; a command `help` does not know is refused. Every listed
    /// command is one `parse` dispatches, though nothing checks that `parse`
    /// dispatches no command the list lacks.
    ///
    /// flip: `parse` checking a command's own `--help` after dispatch → fails at
    /// `export --help`.
    #[test]
    fn help_lists_the_commands_and_shows_each() {
        let args = |s: &[&str]| s.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let help = |s: &[&str]| match parse(&args(s)) {
            Ok(Command::Help(text)) => text,
            other => panic!("{s:?} is not help: {other:?}"),
        };
        for overview in [&["--help"][..], &["-h"], &["help"]] {
            assert_eq!(help(overview), OVERVIEW);
        }
        for (name, usage) in COMMANDS {
            assert!(
                OVERVIEW.contains(&format!("\n  {name} ")),
                "{name} is listed"
            );
            assert_eq!(help(&["help", name]), usage);
            assert!(
                usage.starts_with(&format!(
                    "usage: mastik {}",
                    match name {
                        "gui" => "[gui]",
                        n => n,
                    }
                )),
                "{usage}"
            );
            // Dispatched: a bare command is never "unknown".
            let bare = parse(&args(&[name]));
            assert!(
                !bare
                    .as_ref()
                    .is_err_and(|e| e.starts_with("unknown command")),
                "{name}: {bare:?}"
            );
        }
        assert_eq!(
            help(&["export", "a.mastik", "--png", "--help"]),
            EXPORT_USAGE
        );
        assert_eq!(help(&["check", "-h"]), cli::check::USAGE);
        assert_eq!(
            help(&["--version"]),
            format!("mastik {}", env!("CARGO_PKG_VERSION"))
        );
        assert!(parse(&args(&["help", "exprot"])).is_err());
        assert!(parse(&args(&["--version", "x"])).is_err());
    }

    /// The help's own command lines parse as it says: `gui <file>` opens the file
    /// and refuses anything else, `--help export` is `help export`, and a
    /// document's `--help` is the window's usage. flip: `gui` ignoring what
    /// follows → fails at "gui opens the file".
    #[test]
    fn the_usage_lines_parse_as_the_help_says() {
        let args = |s: &[&str]| s.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        match parse(&args(&["gui", "a.mastik"])) {
            Ok(Command::Gui { open: Some(p) }) => assert!(p.ends_with("a.mastik")),
            other => panic!("gui opens the file: {other:?}"),
        }
        assert_eq!(
            parse(&args(&["gui", "--bogus"])).err().as_deref(),
            Some(GUI_USAGE)
        );
        assert!(matches!(
            parse(&args(&["--help", "export"])),
            Ok(Command::Help(u)) if u == EXPORT_USAGE
        ));
        assert!(matches!(
            parse(&args(&["a.mastik", "--help"])),
            Ok(Command::Help(u)) if u == GUI_USAGE
        ));
    }

    /// Only a GUI launch and Velopack's own re-invocations reach the install hook;
    /// a CLI command, `--version`, `help` or a typo does not.
    ///
    /// flip: `hook_runs` as the negation of a three-subcommand allowlist → fails at
    /// `["exprot", "a.mastik"]`.
    #[test]
    fn only_a_gui_launch_or_velopack_reaches_the_install_hook() {
        let args = |s: &[&str]| s.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        for not in [
            &["export", "a.mastik"][..],
            &["serve", "a.mastik"],
            &["mcp-proxy"],
            &["exprot", "a.mastik"],
            &["--version"],
            &["help"],
        ] {
            assert!(!hook_runs(&args(not)), "{not:?}");
        }
        for hook in [
            &[][..],
            &["gui"],
            &["--veloapp-install", "0.4.0"],
            &["--veloapp-updated", "0.4.0"],
            &["--veloapp-uninstall"],
            &["--VELOAPP-OBSOLETE", "0.4.0"],
        ] {
            assert!(hook_runs(&args(hook)), "{hook:?}");
        }
    }

    /// An argument that is not Unicode is refused, not panicked on — a lone
    /// surrogate on Windows, an invalid byte on Unix.
    #[test]
    fn an_argument_that_is_not_unicode_is_refused() {
        #[cfg(windows)]
        let bad = {
            use std::os::windows::ffi::OsStringExt;
            // A lone trailing surrogate.
            std::ffi::OsString::from_wide(&[0x61, 0xDC00, 0x62])
        };
        #[cfg(unix)]
        let bad = {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(vec![b'a', 0xE9, b'.', b'o'])
        };
        let ok = || std::ffi::OsString::from("export");
        assert_eq!(
            unicode_args([ok(), "a.mastik".into()].into_iter()),
            Ok(vec!["export".to_string(), "a.mastik".to_string()])
        );
        let refused = unicode_args([ok(), bad].into_iter()).unwrap_err();
        assert!(refused.contains("not valid Unicode"), "{refused}");
    }

    /// `window_icon` decodes as the 512px Mastik mark: a transparent corner, the
    /// "m" cut out of the drop, and opaque points on the drop. The size pins the
    /// file, since `icon-64.png` and `icon-1024.png` are the same artwork.
    #[test]
    fn window_icon_is_the_mastik_mark_at_the_size_windows_scales_from() {
        let icon = window_icon();
        assert_eq!((icon.width, icon.height), (512, 512));
        assert_eq!(icon.rgba.len(), 512 * 512 * 4);

        let alpha_at = |x: usize, y: usize| icon.rgba[(y * 512 + x) * 4 + 3];
        assert_eq!(alpha_at(0, 0), 0, "the mark must not fill its box");
        assert_eq!(alpha_at(256, 256), 0, "the m's middle stem is cut out");
        assert_eq!(alpha_at(60, 300), 255, "the left of the drop is solid ink");
        assert_eq!(alpha_at(256, 470), 255, "and so is its bottom");
    }

    #[test]
    fn defaults_to_gui() {
        assert_eq!(parse(&[]), Ok(Command::Gui { open: None }));
        assert_eq!(parse(&["gui".into()]), Ok(Command::Gui { open: None }));
    }

    /// A first argument naming a document opens it, as an absolute path, and reaches
    /// the install hook as a GUI launch does; a typo of a subcommand is still refused.
    /// flip: `names_a_document` answering false → fails at the `.mastik` launch.
    #[test]
    fn a_document_on_the_command_line_opens_in_the_gui() {
        let open = |a: &str| match parse(&[a.to_string()]) {
            Ok(Command::Gui { open: Some(p) }) => Some(p),
            _ => None,
        };
        let named = open("Landing.MASTIK").expect("a .mastik name opens, whatever its case");
        assert!(named.is_absolute() && named.ends_with("Landing.MASTIK"));
        // An existing file of any name opens too (the loader says what is wrong with it).
        let file = std::env::temp_dir().join("mastik-launch-arg-test.txt");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(open(file.to_str().unwrap()), Some(file.clone()));
        let _ = std::fs::remove_file(&file);
        assert!(hook_runs(&["a.mastik".to_string()]));
        assert!(
            parse(&["exprot".into()]).is_err(),
            "not a file, not a .mastik"
        );
        assert!(
            parse(&["--a.mastik".into()]).is_err(),
            "a flag is not a file"
        );
        assert!(
            parse(&["a.mastik".into(), "b.mastik".into()]).is_err(),
            "one document per launch"
        );
    }

    /// `serve` takes no document: an agent picks them with `use_document`.
    #[test]
    fn serve_takes_no_file() {
        assert!(matches!(parse(&["serve".into()]), Ok(Command::Serve)));
        assert!(parse(&["serve".into(), "a.mastik".into()]).is_err());
    }

    #[test]
    fn unknown_command_errors() {
        assert!(parse(&["frobnicate".into()]).is_err());
    }
}
