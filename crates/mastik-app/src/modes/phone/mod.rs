//! Play on a phone: the app serves the prototype player to the local network
//! (`docs/design/prototyping-player.md`, *Play on a phone*). A [`Share`] binds
//! the computer's private-network address on a free port and answers four
//! paths under a random token, to clients in the private ranges alone: the page
//! (the HTML export's player in mirror mode), the document's current version,
//! a stream of new versions, and each phone's report of its screen. Nothing
//! listens otherwise, and dropping the share stops it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

mod lan;
mod server;
use lan::*;
use server::*;

// ── The player's share ──────────────────────────────────────────────────────

use crate::infra::job::Job;
use crate::theme::{self, color};
use crate::ui;
use eframe::egui;
use mastik_core::{Document, NodeId};
use mastik_export::prototype::{Opening, Parts, Player};

/// How long the document must sit still after an edit before the phones are
/// sent it: a drag's commits land as one version, not dozens.
const SETTLE: f64 = 0.25;
/// How long a share waits for its first phone before the card's empty list
/// says where to look.
const UNREACHED: Duration = Duration::from_secs(20);
/// The most phones the card lists; the rest fold into a *+N* row.
const LISTED: usize = 4;
/// The QR code's modules and ground: dark on light whatever the theme, since a
/// camera reads the code, not a person; drawn as artwork, not chrome.
const QR_INK: egui::Color32 = egui::Color32::BLACK;
const QR_GROUND: egui::Color32 = egui::Color32::WHITE;
/// The light margin round the code, in modules, that the QR standard asks for.
const QR_QUIET: usize = 2;

/// The browser player's files: its wasm and its glue script.
type Files = (Vec<u8>, String);

/// *Play on a phone* as the player holds it: the share, or why there is
/// none, and what it last sent the phones.
pub(crate) struct Sharing {
    share: Result<Share, String>,
    /// The browser player's files, kept to write each new page; shared with the
    /// worker that builds a version, so it copies none of the megabytes.
    wasm: Arc<[u8]>,
    glue: Arc<str>,
    /// The version being built on a worker, sent when it lands. One at a time:
    /// an edit meanwhile waits for it, then goes as the next.
    building: Option<(u64, Job<Result<Built, String>>)>,
    /// How many pages were packed (tests only), so a test can tell an edit
    /// played in place from a reload.
    #[cfg(test)]
    packed: usize,
    /// Where the player's files are found for a document: `player_build`, or
    /// a test's stand-in.
    lookup: fn(&Document) -> Result<Files, String>,
    /// The files were looked up for a document that runs scripts, so they are
    /// the scripts player wherever one is built.
    scripts: bool,
    /// The player changed since the phones' page was packed, so the next
    /// version goes as a new page.
    stale_page: bool,
    opening: Opening,
    /// The fonts the page carries, as a count and their bytes, to tell an edit
    /// that needs the page loaded again from one the page can play.
    fonts: (usize, usize),
    version: u64,
    /// egui's clock when the document last changed without being sent.
    owed: Option<f64>,
    /// The link's QR code: its width in modules and each module, dark or not.
    qr: Option<(usize, Vec<bool>)>,
    /// The card is open in the player's side column.
    pub(crate) open: bool,
    /// When the share began serving, for the note a phone that never arrives
    /// gets.
    started: Option<Instant>,
    /// Why the last version could not be built (the flow or frame playing
    /// deleted): said in the card until a version lands again.
    refused: Option<String>,
}

/// What the sharing card asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CardAct {
    Retry,
    Stop,
    Copied,
}

/// One version of what the phones are sent.
struct Built {
    /// The fonts the page carries, as [`Sharing::fonts`] counts them.
    fonts: (usize, usize),
    /// The page, when it was asked for.
    page: Option<Vec<u8>>,
    doc: Vec<u8>,
}

/// The parts for `opening`: the document, and the page written for `version`
/// when `wants_page` asks for it given the fonts counted. The page packs the
/// whole player, megabytes of deflate and base64, so an edit the phones can
/// play in place never packs one.
fn build(
    doc: &Document,
    wasm: &[u8],
    glue: &str,
    opening: Opening,
    version: u64,
    wants_page: impl FnOnce((usize, usize)) -> bool,
) -> Result<Built, String> {
    let parts = Parts::mirror(doc, Player { wasm, glue }, opening)
        .map_err(|e| format!("Cannot share this prototype: {e}"))?;
    let fonts = (
        parts.fonts.len(),
        parts.fonts.iter().map(|f| f.bytes.len()).sum(),
    );
    let frame = match opening {
        Opening::Frame(f) => Some(f),
        Opening::Flow(_) => None::<NodeId>,
    };
    let page = wants_page(fonts).then(|| parts.mirror_html(frame, version).into_bytes());
    Ok(Built {
        fonts,
        page,
        doc: parts.document,
    })
}

impl Sharing {
    /// Start sharing `doc` from `opening`, repainting `ctx` as phones come and
    /// go. A share that cannot start is kept with its reason, for the card.
    pub(crate) fn start(ctx: &egui::Context, doc: &Document, opening: Opening) -> Sharing {
        let mut s = Sharing::stopped(opening);
        s.share = s.begin(ctx, doc);
        s
    }

    /// [`Sharing::start`] with the player's `files`, on `ip`.
    #[cfg(test)]
    pub(crate) fn start_with(
        ctx: &egui::Context,
        doc: &Document,
        opening: Opening,
        files: (Vec<u8>, String),
        ip: Option<IpAddr>,
    ) -> Sharing {
        let mut s = Sharing::stopped(opening);
        s.share = s.begin_with(ctx, doc, files, ip);
        s
    }

    /// A share not yet begun, its card open.
    fn stopped(opening: Opening) -> Sharing {
        Sharing {
            share: Err(String::new()),
            wasm: Arc::from(&[][..]),
            glue: Arc::from(""),
            building: None,
            #[cfg(test)]
            packed: 0,
            lookup: crate::export::prototype::player_build,
            scripts: false,
            stale_page: false,
            opening,
            fonts: (0, 0),
            version: 1,
            owed: None,
            qr: None,
            open: true,
            started: None,
            refused: None,
        }
    }

    /// The share, or why there is none.
    fn begin(&mut self, ctx: &egui::Context, doc: &Document) -> Result<Share, String> {
        let files = (self.lookup)(doc).map_err(|_| {
            "The browser player is not built, so there is nothing to serve".to_string()
        })?;
        // A test listens on this computer alone: on its network's address, the
        // firewall would ask whoever runs it.
        let ip = match cfg!(test) {
            true => Some(std::net::Ipv4Addr::LOCALHOST.into()),
            false => local_ip(),
        };
        self.begin_with(ctx, doc, files, ip)
    }

    /// [`Sharing::begin`] with the player's `files`, on `ip` (`None` off a
    /// network).
    fn begin_with(
        &mut self,
        ctx: &egui::Context,
        doc: &Document,
        (wasm, glue): (Vec<u8>, String),
        ip: Option<IpAddr>,
    ) -> Result<Share, String> {
        let Built {
            fonts,
            page,
            doc: bytes,
        } = build(doc, &wasm, &glue, self.opening, self.version, |_| true)?;
        let page = page.unwrap_or_default();
        #[cfg(test)]
        {
            self.packed += 1;
        }
        let wake = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let started = match ip {
            Some(ip) => Share::start_on(ip, page, bytes, self.version, wake),
            None => Err(Refused::NoNetwork),
        };
        let share = started.map_err(|e| match e {
            Refused::NoNetwork => {
                "Not on a network. Connect this computer to Wi-Fi or a cable, and the code \
                 appears here"
                    .to_string()
            }
            Refused::Bind(why) => format!("Cannot listen on this network: {why}"),
        })?;
        self.qr = qrcode::QrCode::new(share.url.as_bytes()).ok().map(|code| {
            let w = code.width();
            let dark = code
                .to_colors()
                .into_iter()
                .map(|c| c == qrcode::Color::Dark)
                .collect();
            (w, dark)
        });
        (self.wasm, self.glue, self.fonts) = (wasm.into(), glue.into(), fonts);
        self.building = None;
        self.scripts = !crate::modes::player::scripts_played(doc).is_empty();
        self.stale_page = false;
        self.started = Some(Instant::now());
        Ok(share)
    }

    /// Try again after a refusal.
    pub(crate) fn retry(&mut self, ctx: &egui::Context, doc: &Document) {
        self.share = self.begin(ctx, doc);
    }

    /// Whether the phones are being served.
    pub(crate) fn is_sharing(&self) -> bool {
        self.share.is_ok()
    }

    /// How many phones are listening now, for the bar's count.
    pub(crate) fn following(&self) -> usize {
        self.share
            .as_ref()
            .map_or(0, |s| s.phones().iter().filter(|p| p.live).count())
    }

    /// The document changed at `now` (egui's clock).
    pub(crate) fn changed(&mut self, now: f64) {
        self.owed = Some(now);
    }

    /// Play restarted on `opening` at `now`: the phones' page is packed for it
    /// and goes out as a new page, so a phone opens on what the app plays and an
    /// edit is not trimmed to a flow or frame play has left.
    pub(crate) fn set_opening(&mut self, opening: Opening, now: f64) {
        if opening != self.opening {
            self.opening = opening;
            self.stale_page = true;
            self.owed = Some(now);
        }
    }

    /// Send the phones `doc` once it has sat still for [`SETTLE`]: as a new
    /// version they play where they are, or as a new page when it needs fonts
    /// the page lacks or a script the page's player cannot run. The version is
    /// built on a worker and sent when a later call finds it landed. Asks for a
    /// repaint while one is owed. `res` is `doc` laid out here: the worker
    /// registers its faces and every one this thread holds, or it would lay
    /// the text out in Inter alone.
    pub(crate) fn send(
        &mut self,
        ctx: &egui::Context,
        doc: &Document,
        res: &mastik_core::Resolved,
        now: f64,
    ) {
        if self.share.is_err() {
            return;
        }
        self.land();
        if self.building.is_some() {
            return;
        }
        let Some(at) = self.owed else {
            return;
        };
        if now - at < SETTLE {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(SETTLE));
            return;
        }
        self.owed = None;
        if !self.scripts && !crate::modes::player::scripts_played(doc).is_empty() {
            // Looked up once: a scripts player that isn't built falls back to
            // the plain one, which is no reason for a new page.
            self.scripts = true;
            if let Ok((wasm, glue)) = (self.lookup)(doc)
                && (*wasm != *self.wasm || *glue != *self.glue)
            {
                (self.wasm, self.glue, self.stale_page) = (wasm.into(), glue.into(), true);
            }
        }
        let version = self.version + 1;
        let (known, stale) = (self.fonts, self.stale_page);
        let (doc, fonts, wasm, glue, opening) = (
            doc.clone(),
            // Every face this thread holds, so the worker finds every face play
            // may draw as the first page's build on this thread counted them,
            // or each edit would ask for a new page. Handed over rather than
            // found here: finding them lays the document out once per mode.
            res.text_fonts()
                .into_iter()
                .chain(mastik_core::text::registered_font_data())
                .collect::<Vec<_>>(),
            Arc::clone(&self.wasm),
            Arc::clone(&self.glue),
            self.opening,
        );
        let job = Job::spawn("mastik-phone-build", ctx, move || {
            mastik_core::text::register_font_data(&fonts);
            build(&doc, &wasm, &glue, opening, version, |f| {
                stale || f != known
            })
        });
        self.building = Some((version, job));
    }

    /// Send the version built on the worker, once it has landed. One the trim
    /// refuses (the flow playing deleted) leaves the phones where they are, and
    /// the card says why until one lands again.
    fn land(&mut self) {
        let Some((version, job)) = &self.building else {
            return;
        };
        let built = match job.poll() {
            Ok(None) => return,
            Ok(Some(built)) => built,
            Err(()) => Err("Cannot share this prototype: building it failed".to_owned()),
        };
        let version = *version;
        self.building = None;
        let Built {
            fonts,
            page,
            doc: bytes,
        } = match built {
            Ok(built) => built,
            Err(why) => {
                self.refused = Some(why);
                return;
            }
        };
        self.refused = None;
        let Ok(share) = &self.share else {
            return;
        };
        self.version = version;
        match page {
            None => share.publish(bytes, version),
            Some(page) => {
                #[cfg(test)]
                {
                    self.packed += 1;
                }
                (self.fonts, self.stale_page) = (fonts, false);
                share.reload(page, bytes, version);
            }
        }
    }

    /// [`Sharing::send`], then waiting for the worker's version and sending it
    /// (tests only).
    #[cfg(test)]
    fn send_settled(&mut self, ctx: &egui::Context, doc: &Document, now: f64) {
        let res = mastik_core::Resolved::settled(&mut doc.clone());
        self.send(ctx, doc, &res, now);
        let until = Instant::now() + Duration::from_secs(10);
        while self.building.is_some() {
            assert!(Instant::now() < until, "the version is built");
            std::thread::yield_now();
            self.land();
        }
    }

    /// The card in the player's side column, `ui`'s width: the code, the link,
    /// the phones following and *Stop sharing*; or why it cannot share. `doc` is
    /// the played document, whose screens the phones name.
    pub(crate) fn card(&self, ui: &mut egui::Ui, doc: &Document) -> Option<CardAct> {
        let mut act = None;
        let w = ui.available_width();
        // The player's side column's row pitch, as its state card keeps.
        ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
        ui.label(ui::eyebrow("Play on a phone"));
        let share = match &self.share {
            Ok(share) => share,
            Err(why) => {
                ui::empty_note(ui, why);
                let b = ui::label_button(
                    ui,
                    "Try again",
                    egui::vec2(w, ui::CONTROL_H),
                    ui::FieldButton::Off,
                );
                if b.clicked() {
                    act = Some(CardAct::Retry);
                }
                return act;
            }
        };
        if let Some((n, dark)) = &self.qr {
            let side = w.min(180.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, side), egui::Sense::hover());
            let rect = egui::Rect::from_center_size(rect.center(), egui::vec2(side, side));
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 4.0, QR_GROUND);
            let cell = side / (*n + 2 * QR_QUIET) as f32;
            for (i, on) in dark.iter().enumerate() {
                if *on {
                    let (x, y) = ((i % n + QR_QUIET) as f32, (i / n + QR_QUIET) as f32);
                    let at = rect.min + egui::vec2(x * cell, y * cell);
                    // A hair over, so neighbouring modules leave no seam.
                    painter.rect_filled(
                        egui::Rect::from_min_size(at, egui::vec2(cell + 0.5, cell + 0.5)),
                        0.0,
                        QR_INK,
                    );
                }
            }
        }
        let help = match cfg!(windows) {
            // The first share raises the system's firewall prompt; said before it
            // appears, and on every share, so the card keeps one size.
            true => {
                "Scan with the phone's camera. It must be on the same Wi-Fi as this computer. \
                 Windows may ask to let Mastik through its firewall: allow it so the phone can \
                 reach this computer."
            }
            false => "Scan with the phone's camera. It must be on the same Wi-Fi as this computer.",
        };
        ui.add(
            egui::Label::new(
                egui::RichText::new(help)
                    .size(ui::SMALL_PT)
                    .color(theme::text::dim()),
            )
            .wrap(),
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            // A cut label already tips its whole text; a second tip would stack.
            ui.add_sized(
                egui::vec2(w - ui::CONTROL_H - ui::CARD_COL_GAP, ui::CONTROL_H),
                egui::Label::new(
                    egui::RichText::new(&share.url)
                        .size(ui::SMALL_PT)
                        .color(theme::text::muted()),
                )
                .truncate(),
            );
            let b = ui::field_button(ui, theme::icon::COPY, ui::CONTROL_H, ui::FieldButton::Off)
                .on_hover_text("Copy link");
            if b.clicked() {
                ui.ctx().copy_text(share.url.clone());
                act = Some(CardAct::Copied);
            }
        });
        // Said, or the phones would read as following edits that no longer reach them.
        if let Some(why) = &self.refused {
            let said = format!("Edits no longer reach the phones. {why}");
            ui::note_line(ui, theme::icon::WARNING, theme::color::warn(), &said, None);
        }
        ui.label(ui::eyebrow("Following"));
        let phones = share.phones();
        // The list keeps one height whatever it holds, so the card never jumps.
        let row_h = ui::MENU_ROW_H;
        let (list, _) =
            ui.allocate_exact_size(egui::vec2(w, row_h * LISTED as f32), egui::Sense::hover());
        let mut rows = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(list)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        rows.spacing_mut().item_spacing.y = 0.0;
        if phones.is_empty() {
            // A declined firewall prompt cannot be seen from here: a phone that
            // never arrives is the sign, so the note says where to look.
            let waited = self.started.is_some_and(|t| t.elapsed() >= UNREACHED);
            let note = match (cfg!(windows) && waited, waited) {
                (true, _) => {
                    // Windows joins a new Wi-Fi as Public, so the advice names both.
                    "No phone yet. If the page will not open on the phone, allow Mastik through \
                     Windows Firewall on this network, private or public, then try again"
                }
                (false, true) => {
                    "No phone yet. If the page will not open on the phone, check that both are on \
                     the same network"
                }
                _ => "No phone yet",
            };
            ui::empty_note(&mut rows, note);
            if waited {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            } else {
                ui.ctx().request_repaint_after(UNREACHED);
            }
        }
        let shown = if phones.len() > LISTED {
            LISTED - 1
        } else {
            LISTED
        };
        for p in phones.iter().take(shown) {
            phone_row(&mut rows, w, row_h, p, doc);
        }
        if phones.len() > LISTED {
            ui::more_row(
                &mut rows,
                row_h,
                &ui::count(phones.len() - shown, "more phone"),
            );
        }
        let b = ui::label_button(
            ui,
            "Stop sharing",
            egui::vec2(w, ui::CONTROL_H),
            ui::FieldButton::Danger,
        );
        if b.clicked() {
            act = Some(CardAct::Stop);
        }
        act
    }
}

/// A phone's reported frame name as drawn. The page reports the name alone, so
/// private mode finds the screen of that name in the played `doc` and draws
/// its masked name, or *Frame* when none has it.
fn screen_shown<'a>(doc: &'a Document, screen: &'a str) -> std::borrow::Cow<'a, str> {
    if !crate::private::on() {
        return std::borrow::Cow::Borrowed(screen);
    }
    doc.page_ids()
        .filter_map(|p| doc.get(p))
        .flat_map(|p| p.children().iter().copied())
        .find(|&id| doc.get(id).is_some_and(|n| n.name() == screen))
        .map_or(std::borrow::Cow::Borrowed("Frame"), |id| {
            crate::private::layer(doc, id)
        })
}

/// One phone in the card's list: a dot (lit while it listens, grey while it
/// sleeps), its browser and the frame it shows.
fn phone_row(ui: &mut egui::Ui, w: f32, h: f32, p: &Phone, doc: &Document) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let dot = match p.live {
        true => color::saved(),
        false => theme::text::faint(),
    };
    painter.circle_filled(egui::pos2(rect.left() + 4.0, rect.center().y), 3.0, dot);
    let name = painter.layout_no_wrap(
        p.name.clone(),
        egui::FontId::proportional(ui::SMALL_PT),
        theme::text::strong(),
    );
    let name_w = name.size().x;
    painter.galley(
        egui::pos2(rect.left() + 14.0, rect.center().y - name.size().y / 2.0),
        name,
        theme::text::strong(),
    );
    let room = rect.right() - (rect.left() + 14.0 + name_w + 8.0);
    if room > 16.0 && !p.screen.is_empty() {
        let mut job = egui::text::LayoutJob::simple_singleline(
            screen_shown(doc, &p.screen).into_owned(),
            egui::FontId::proportional(ui::SMALL_PT),
            theme::text::dim(),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let screen = painter.layout_job(job);
        painter.galley(
            egui::pos2(
                rect.right() - screen.size().x,
                rect.center().y - screen.size().y / 2.0,
            ),
            screen,
            theme::text::dim(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    /// One request to `share` on loopback, answered whole.
    fn get(share: &Share, request: &str) -> String {
        let addr = share.url.trim_start_matches("http://");
        let host = addr.split('/').next().expect("host");
        let mut s = TcpStream::connect(host).expect("connect");
        s.write_all(request.as_bytes()).expect("send");
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    fn share() -> Share {
        Share::start_on(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            b"<html>page</html>".to_vec(),
            b"DOC1".to_vec(),
            1,
            || {},
        )
        .expect("a share on loopback")
    }

    fn token_of(share: &Share) -> String {
        share.url.rsplit('/').nth(1).expect("token").to_string()
    }

    /// The page and the document are served under the token alone; any other
    /// path, or another token, is not found.
    ///
    /// flip: `answer` not checking the token → fails at "another token".
    #[test]
    fn the_page_and_document_are_served_under_the_token() {
        let share = share();
        let t = token_of(&share);
        let page = get(&share, &format!("GET /{t}/ HTTP/1.1\r\n\r\n"));
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(page.ends_with("<html>page</html>"), "the page");
        let doc = get(&share, &format!("GET /{t}/doc?v=1 HTTP/1.1\r\n\r\n"));
        assert!(doc.ends_with("DOC1"), "the document");
        let moved = get(&share, &format!("GET /{t} HTTP/1.1\r\n\r\n"));
        assert!(moved.contains(&format!("Location: /{t}/")), "{moved}");
        let other = get(&share, "GET /AAAAAAAAAAAAAAAAAAAAAA/ HTTP/1.1\r\n\r\n");
        assert!(other.starts_with("HTTP/1.1 404"), "another token: {other}");
    }

    /// A phone that opens the stream is told a short reconnect wait and hears the
    /// current version, then each one published; its status names its screen;
    /// when the share stops it hears `stop`.
    ///
    /// flip: `Share::publish` not sending to the streams → fails at "a line",
    /// the read timing out where the new version should be.
    #[test]
    fn a_phone_hears_each_version_and_the_stop() {
        let share = share();
        let t = token_of(&share);
        let host = share
            .url
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap()
            .to_string();
        let mut events = TcpStream::connect(&host).expect("connect");
        events
            .write_all(
                format!(
                    "GET /{t}/events?id=p1 HTTP/1.1\r\nUser-Agent: Mozilla/5.0 (Linux; \
                     Android 14) Chrome/130.0 Mobile Safari/537.36\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();
        events
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(events);
        let mut line = String::new();
        while line != "\r\n" {
            line.clear();
            reader.read_line(&mut line).expect("a head line");
        }
        line.clear();
        reader
            .read_line(&mut line)
            .expect("the stream's first line");
        assert_eq!(
            line,
            format!("retry: {RETRY_MS}\n"),
            "a short reconnect wait"
        );
        let mut next_event = || loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("a line");
            if let Some(d) = line.trim_end().strip_prefix("data: ") {
                return d.to_string();
            }
        };
        assert_eq!(next_event(), "1", "the current version first");
        let body = r#"{"id":"p1","screen":"Cart"}"#;
        let ok = get(
            &share,
            &format!(
                "POST /{t}/status HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(ok.starts_with("HTTP/1.1 204"), "{ok}");
        let phones = share.phones();
        assert_eq!(phones.len(), 1);
        assert_eq!(phones[0].name, "Android · Chrome");
        assert_eq!(phones[0].screen, "Cart");
        assert!(phones[0].live, "listening");
        share.publish(b"DOC2".to_vec(), 2);
        assert_eq!(next_event(), "2", "hears the new version");
        drop(share);
        assert_eq!(next_event(), "stop", "hears the stop");
    }

    /// A phone whose page is older than the one served (it slept through a
    /// reload) hears `reload` first when it reconnects; one on the current page
    /// hears the version.
    /// flip: `listen` ignoring `page` → fails at "a missed reload".
    #[test]
    fn a_phone_that_missed_a_reload_hears_it_on_reconnect() {
        let share = share();
        let t = token_of(&share);
        share.reload(b"PAGE2".to_vec(), b"DOC2".to_vec(), 2);
        let host = share.url.trim_start_matches("http://").split('/').next();
        let host = host.expect("host").to_string();
        let first = |page: u64| {
            let mut events = TcpStream::connect(&host).expect("connect");
            events
                .write_all(format!("GET /{t}/events?id=p1&page={page} HTTP/1.1\r\n\r\n").as_bytes())
                .unwrap();
            events
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(events);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("a line");
                if let Some(d) = line.trim_end().strip_prefix("data: ") {
                    return d.to_string();
                }
            }
        };
        assert_eq!(first(1), "reload", "a missed reload");
        assert_eq!(first(2), "2", "the current page hears the version");
    }

    /// A phone that sat on one screen longer than `FORGET` and then closes its
    /// stream stays listed, greyed, rather than vanishing at once.
    /// flip: `Shared::went_quiet` not refreshing `seen` → fails at "still listed".
    #[test]
    fn a_phone_quiet_for_long_is_greyed_when_it_sleeps() {
        let share = share();
        let t = token_of(&share);
        let host = share.url.trim_start_matches("http://").split('/').next();
        let mut events = TcpStream::connect(host.expect("host")).expect("connect");
        events
            .write_all(format!("GET /{t}/events?id=p1 HTTP/1.1\r\n\r\n").as_bytes())
            .unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while !share.phones().iter().any(|p| p.live) {
            assert!(Instant::now() < until, "fixture: listening");
            std::thread::sleep(Duration::from_millis(10));
        }
        lock(&share.shared).phones[0].seen = Instant::now()
            .checked_sub(FORGET * 2)
            .expect("a clock past two minutes");
        drop(events);
        // A write to a closed stream fails only once the peer's reset is back.
        let mut version = 2;
        while lock(&share.shared).phones.iter().any(|p| p.live) {
            assert!(Instant::now() < until, "fixture: the stream fails");
            share.publish(b"DOC".to_vec(), version);
            version += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        let phones = share.phones();
        assert_eq!(phones.len(), 1, "still listed");
        assert!(!phones[0].live, "greyed");
    }

    /// Only private, link-local and loopback addresses may follow.
    #[test]
    fn only_the_private_network_is_allowed() {
        for ip in [
            "192.168.1.24",
            "10.0.0.5",
            "172.16.3.1",
            "127.0.0.1",
            "169.254.1.1",
            "fd00::1",
            "fe80::1",
            "::1",
            "::ffff:192.168.0.2",
        ] {
            assert!(allowed(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "172.32.0.1", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!allowed(ip.parse().unwrap()), "{ip}");
        }
    }

    /// A browser is named by its device and browser, Chrome on iOS as Chrome
    /// and Edge before the Chrome its agent also names.
    #[test]
    fn a_browser_is_named_at_its_coarsest() {
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 \
                      (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
        assert_eq!(browser_name(iphone), "iPhone · Safari");
        let crios = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) CriOS/130.0 Mobile Safari/604.1";
        assert_eq!(browser_name(crios), "iPhone · Chrome");
        let edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/130.0 Safari/537.36 Edg/130.0";
        assert_eq!(browser_name(edge), "Windows · Edge");
    }

    /// An edit reaches a following phone as a new version once the document
    /// has sat still, built on a worker; the document it fetches carries the
    /// edit, and an edit needing no new fonts packs no page.
    ///
    /// flip: `Sharing::send` not waiting for the document to settle → fails at
    /// "nothing before it settles"; `build` packing the page whether asked or
    /// not → fails at "the new version" (a reload instead).
    #[test]
    fn an_edit_reaches_the_phone_once_it_settles() {
        use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
        use mastik_core::{IdSource, NodeKind, Operation, Transaction};
        let mut ids = IdSource::new(0x91);
        let page = ids.mint();
        let mut doc = Document::new(page);
        let frame = ids.mint();
        let make = |id, name: &str| Operation::CreateNode {
            id,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(100.0, 80.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: Some(name.into()),
        };
        doc.apply(&Transaction(vec![make(frame, "Home")]))
            .expect("a frame");
        let ctx = crate::theme::test_context();
        let opening = Opening::Frame(frame);
        let mut s = Sharing::start_with(
            &ctx,
            &doc,
            opening,
            (b"\0asm".to_vec(), "let wasm_bindgen;".into()),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        );
        assert_eq!(s.packed, 1, "control: the first page is packed");
        let share = s.share.as_ref().expect("sharing on loopback");
        let host = share
            .url
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap()
            .to_string();
        let t = share.url.rsplit('/').nth(1).unwrap().to_string();
        let mut events = TcpStream::connect(&host).expect("connect");
        events
            .write_all(format!("GET /{t}/events?id=p HTTP/1.1\r\n\r\n").as_bytes())
            .unwrap();
        events
            .set_read_timeout(Some(Duration::from_millis(800)))
            .unwrap();
        let mut reader = BufReader::new(events);
        let mut next_event = || loop {
            let mut line = String::new();
            reader.read_line(&mut line).ok()?;
            if let Some(d) = line.trim_end().strip_prefix("data: ") {
                return Some(d.to_string());
            }
        };
        assert_eq!(next_event().as_deref(), Some("1"), "fixture: version 1");
        let other = ids.mint();
        doc.apply(&Transaction(vec![make(other, "Added")]))
            .expect("an edit");
        s.changed(10.0);
        let res = mastik_core::Resolved::settled(&mut doc.clone());
        s.send(&ctx, &doc, &res, 10.1);
        assert_eq!(next_event(), None, "nothing before it settles");
        s.send(&ctx, &doc, &res, 10.0 + SETTLE);
        assert!(s.building.is_some(), "built on a worker, off the UI thread");
        s.send_settled(&ctx, &doc, 10.0 + SETTLE);
        assert_eq!(next_event().as_deref(), Some("2"), "the new version");
        assert_eq!(s.packed, 1, "no page packed for an edit played in place");
        let mut req = TcpStream::connect(&host).unwrap();
        req.write_all(format!("GET /{t}/doc?v=2 HTTP/1.1\r\n\r\n").as_bytes())
            .unwrap();
        let mut out = Vec::new();
        let _ = req.read_to_end(&mut out);
        let at = out
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("a head")
            + 4;
        let sent = mastik_core::io::load(&out[at..]).expect("the document loads");
        assert!(sent.get(other).is_some(), "carries the edit");
    }

    /// Play restarted on another frame moves the share's opening with it: the
    /// next version is a new page for that frame, and deleting the frame
    /// sharing began on no longer stops every later version.
    ///
    /// flip: `Sharing::set_opening` leaving the opening as it was → fails at "a
    /// page for the new opening".
    #[test]
    fn a_restart_elsewhere_moves_the_phones_opening() {
        use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
        use mastik_core::{IdSource, NodeKind, Operation, Transaction};
        let mut ids = IdSource::new(0x92);
        let page = ids.mint();
        let mut doc = Document::new(page);
        let (first, second) = (ids.mint(), ids.mint());
        let make = |id, name: &str| Operation::CreateNode {
            id,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(100.0, 80.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: Some(name.into()),
        };
        doc.apply(&Transaction(vec![
            make(first, "Home"),
            make(second, "Next"),
        ]))
        .expect("two frames");
        let ctx = crate::theme::test_context();
        let mut s = Sharing::start_with(
            &ctx,
            &doc,
            Opening::Frame(first),
            (b"\0asm".to_vec(), "let wasm_bindgen;".into()),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        );
        assert_eq!(s.packed, 1, "control: the first page is packed");
        s.set_opening(Opening::Frame(second), 10.0);
        doc.apply(&Transaction(vec![Operation::DeleteNode { id: first }]))
            .expect("the first frame deleted");
        s.changed(10.0);
        s.send_settled(&ctx, &doc, 10.0 + SETTLE);
        assert_eq!(s.packed, 2, "a page for the new opening");
    }

    /// A version the trim refuses (the frame playing deleted) is said in the
    /// card's state until one lands again.
    /// flip: `land` dropping a refused build without keeping its reason →
    /// fails at "said".
    #[test]
    fn a_refused_version_is_said_until_one_lands() {
        use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
        use mastik_core::{IdSource, NodeKind, Operation, Transaction};
        let mut ids = IdSource::new(0x93);
        let page = ids.mint();
        let mut doc = Document::new(page);
        let (first, second) = (ids.mint(), ids.mint());
        let make = |id, name: &str| Operation::CreateNode {
            id,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(100.0, 80.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: Some(name.into()),
        };
        doc.apply(&Transaction(vec![
            make(first, "Home"),
            make(second, "Next"),
        ]))
        .expect("two frames");
        let ctx = crate::theme::test_context();
        let mut s = Sharing::start_with(
            &ctx,
            &doc,
            Opening::Frame(first),
            (b"\0asm".to_vec(), "let wasm_bindgen;".into()),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        );
        assert!(s.refused.is_none(), "control: the first version lands");
        doc.apply(&Transaction(vec![Operation::DeleteNode { id: first }]))
            .expect("the frame playing deleted");
        s.changed(10.0);
        s.send_settled(&ctx, &doc, 10.0 + SETTLE);
        assert!(s.refused.is_some(), "said");
        s.set_opening(Opening::Frame(second), 20.0);
        s.changed(20.0);
        s.send_settled(&ctx, &doc, 20.0 + SETTLE);
        assert!(s.refused.is_none(), "cleared once a version lands");
    }

    /// An edit to a document whose text is set in a face other than Inter, its
    /// family bound to a variable whose other mode names another face, is
    /// played in place: the worker lays the text out in every face the first
    /// page carries, so it asks for no new page.
    ///
    /// flip: `Sharing::send`'s job handed the current mode's faces alone
    /// (`text_fonts`, without `registered_font_data`) → fails at "played in
    /// place" (a reload, one face counted).
    #[test]
    fn an_edit_keeps_the_faces_the_page_carries() {
        use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
        use mastik_core::variable::{
            Cell, CollectionId, Mode, TEXT_FAMILY, VarKind, Variable, text_vars_at,
        };
        use mastik_core::{IdSource, NodeKind, Operation, Transaction};
        let emoji = include_bytes!("../../../assets/fonts/NotoEmoji.ttf");
        for alias in ["Phone Emoji", "Phone Emoji Two"] {
            assert!(
                mastik_core::text::register_fonts_as(emoji.to_vec(), alias),
                "fixture: registered under an alias"
            );
        }
        let mut ids = IdSource::new(0x94);
        let page = ids.mint();
        let mut doc = Document::new(page);
        let (frame, label) = (ids.mint(), ids.mint());
        let text = NodeKind::Text {
            content: "😀".into(),
            style: Box::new(mastik_core::TextStyle {
                font_family: "Phone Emoji".into(),
                font_size: 16.0,
                ..Default::default()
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
        let make = |id, parent, kind| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: Some(Affine::IDENTITY),
            name: None,
        };
        let board = NodeKind::Artboard {
            size: Size::new(100.0, 80.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        let (one, two, family) = (ids.mint_mode(), ids.mint_mode(), ids.mint_var());
        let mode = |id, name: &str, index| Operation::AddMode {
            collection: CollectionId::FIRST,
            mode: Mode {
                id,
                name: name.into(),
            },
            index,
            cells: vec![],
        };
        doc.apply(&Transaction(vec![
            make(frame, page, board.clone()),
            make(label, frame, text),
            mode(one, "One", 0),
            mode(two, "Two", 1),
            Operation::AddVariable {
                var: Variable {
                    id: family,
                    name: "font".into(),
                    kind: VarKind::String,
                    cells: [
                        (one, Cell::String("Phone Emoji".into())),
                        (two, Cell::String("Phone Emoji Two".into())),
                    ]
                    .into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ]))
        .expect("a frame and its text");
        let bind =
            mastik_core::build::bind_text_ops(&doc, label, text_vars_at(TEXT_FAMILY, family));
        doc.apply(&Transaction(bind)).expect("bound");
        let ctx = crate::theme::test_context();
        let mut s = Sharing::start_with(
            &ctx,
            &doc,
            Opening::Frame(frame),
            (b"\0asm".to_vec(), "let wasm_bindgen;".into()),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        );
        assert_eq!(s.fonts.0, 2, "fixture: the first page carries both faces");
        let share = s.share.as_ref().expect("sharing on loopback");
        let host = share.url.trim_start_matches("http://").split('/').next();
        let mut events = TcpStream::connect(host.expect("host")).expect("connect");
        let t = token_of(share);
        events
            .write_all(format!("GET /{t}/events?id=p HTTP/1.1\r\n\r\n").as_bytes())
            .unwrap();
        events
            .set_read_timeout(Some(Duration::from_millis(800)))
            .unwrap();
        let mut reader = BufReader::new(events);
        let mut next_event = || loop {
            let mut line = String::new();
            reader.read_line(&mut line).ok()?;
            if let Some(d) = line.trim_end().strip_prefix("data: ") {
                return Some(d.to_string());
            }
        };
        assert_eq!(next_event().as_deref(), Some("1"), "fixture: version 1");
        doc.apply(&Transaction(vec![make(ids.mint(), page, board)]))
            .expect("an edit");
        s.changed(10.0);
        s.send_settled(&ctx, &doc, 10.0 + SETTLE);
        assert_eq!(next_event().as_deref(), Some("2"), "played in place");
        assert_eq!(s.fonts.0, 2, "the faces still counted");
    }

    /// A *Run script* added while sharing a document without one looks the
    /// player up again, once, and sends the phones a new page with the scripts
    /// player; the next edit is played in place.
    /// flip: `Sharing::send` not looking the player up when a script arrives →
    /// fails at "a new page".
    #[test]
    fn a_script_added_while_sharing_reloads_the_scripts_player() {
        use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
        use mastik_core::prototype::{Action, Reaction, Trigger};
        use mastik_core::{IdSource, Keyed, NodeKind, Operation, Script, Transaction};
        use std::sync::atomic::AtomicUsize;
        static LOOKED_UP: AtomicUsize = AtomicUsize::new(0);
        let mut ids = IdSource::new(0x93);
        let page = ids.mint();
        let mut doc = Document::new(page);
        let frame = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: frame,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(100.0, 80.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: Some("Home".into()),
        }]))
        .expect("a frame");
        let ctx = crate::theme::test_context();
        let mut s = Sharing::start_with(
            &ctx,
            &doc,
            Opening::Frame(frame),
            (b"\0asm".to_vec(), "let plain;".into()),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        );
        s.lookup = |_| {
            LOOKED_UP.fetch_add(1, Ordering::Relaxed);
            Ok((b"\0asm scripts".to_vec(), "let scripts;".into()))
        };
        let share = s.share.as_ref().expect("sharing on loopback");
        let host = share.url.trim_start_matches("http://").split('/').next();
        let mut events = TcpStream::connect(host.expect("host")).expect("connect");
        let t = token_of(share);
        events
            .write_all(format!("GET /{t}/events?id=p HTTP/1.1\r\n\r\n").as_bytes())
            .unwrap();
        events
            .set_read_timeout(Some(Duration::from_millis(800)))
            .unwrap();
        let mut reader = BufReader::new(events);
        let mut next_event = || loop {
            let mut line = String::new();
            reader.read_line(&mut line).ok()?;
            if let Some(d) = line.trim_end().strip_prefix("data: ") {
                return Some(d.to_string());
            }
        };
        assert_eq!(next_event().as_deref(), Some("1"), "fixture: version 1");
        let script = ids.mint_script();
        let reactions = vec![Keyed::new(
            ids.mint_item(),
            Reaction {
                trigger: Trigger::Click,
                actions: vec![Keyed::new(ids.mint_item(), Action::RunScript { script })],
            },
        )];
        doc.apply(&Transaction(vec![
            Operation::AddScript {
                script: Script {
                    id: script,
                    name: "Shake".into(),
                    source: "print(1)".into(),
                },
                index: 0,
            },
            Operation::SetReactions {
                id: frame,
                reactions,
            },
        ]))
        .expect("a script run on click");
        assert!(
            !crate::modes::player::scripts_played(&doc).is_empty(),
            "fixture: the script is run"
        );
        s.changed(10.0);
        s.send_settled(&ctx, &doc, 10.0 + SETTLE);
        assert_eq!(next_event().as_deref(), Some("reload"), "a new page");
        assert_eq!(&*s.glue, "let scripts;", "the scripts player");
        s.changed(20.0);
        s.send_settled(&ctx, &doc, 20.0 + SETTLE);
        assert_eq!(next_event().as_deref(), Some("3"), "then played in place");
        assert_eq!(LOOKED_UP.load(Ordering::Relaxed), 1, "looked up once");
    }

    /// A request longer than the limit, or with a body over it, is refused.
    #[test]
    fn an_oversized_request_is_refused() {
        let long = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_HEAD));
        assert!(read_request(&mut long.as_bytes()).is_none(), "head");
        let body = format!(
            "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY + 1
        );
        assert!(read_request(&mut body.as_bytes()).is_none(), "body");
        let ok = "GET /t/events?id=a HTTP/1.1\r\nUser-Agent: X\r\n\r\n";
        let req = read_request(&mut ok.as_bytes()).expect("read");
        assert_eq!(
            (req.path.as_str(), req.query.as_str(), req.agent.as_str()),
            ("/t/events", "id=a", "X")
        );
    }

    /// A reply hands the socket its body a `PIECE` at a time, whole and in
    /// order, so the write timeout bounds each piece rather than the body. Not a
    /// loopback test: Windows loopback takes a 16 MB send at once, so a slow
    /// reader there never trips the timeout with or without the pieces.
    /// flip: `reply` writing the body in one `write_all` → fails at "a piece".
    #[test]
    fn a_reply_is_written_a_piece_at_a_time() {
        /// Every byte written, and the longest single write.
        #[derive(Default)]
        struct Socket {
            got: Vec<u8>,
            longest: usize,
        }
        impl Write for Socket {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.longest = self.longest.max(buf.len());
                self.got.extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let body: Vec<u8> = (0..PIECE * 5 + 17).map(|i| (i % 251) as u8).collect();
        let mut socket = Socket::default();
        reply(&mut socket, "200 OK", "application/octet-stream", &body).expect("written");
        assert!(socket.longest <= PIECE, "a piece: {}", socket.longest);
        assert!(socket.got.ends_with(&body), "every byte, in order");
    }

    /// In private mode a phone's row draws the screen it reports masked, as the
    /// player's own card does.
    /// flip: `screen_shown` passing the reported name through → fails at "masked".
    #[test]
    fn a_phone_row_masks_its_screen_in_private_mode() {
        use mastik_core::kurbo::Size;
        use mastik_core::{IdSource, NodeKind, Operation, Transaction};
        let mut ids = IdSource::new(0x9A0);
        let root = ids.mint();
        let frame = ids.mint();
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: frame,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 800.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some("Zqx pricing".into()),
        }]))
        .expect("a screen");
        let phone = Phone {
            id: "p1".into(),
            name: "Android · Chrome".into(),
            screen: "Zqx pricing".into(),
            live: true,
            seen: Instant::now(),
        };
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let drawn = || {
            let out = ctx.run_ui(Default::default(), |ui| {
                phone_row(ui, 320.0, ui::MENU_ROW_H, &phone, &doc);
            });
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert!(
            drawn().iter().any(|t| t == "Zqx pricing"),
            "control: the name"
        );
        crate::private::set(true);
        let masked = drawn();
        crate::private::set(false);
        assert!(
            !masked.iter().any(|t| t.contains("Zqx"))
                && masked.iter().any(|t| t.starts_with("Frame")),
            "masked: {masked:?}"
        );
    }

    /// The share's address is the Wi-Fi's when a VPN tunnel carries the routes,
    /// the routed one when the adapters could not be read, a routed address a
    /// LAN adapter holds before another LAN address, and never a tunnel's when
    /// no LAN adapter qualified (the host's address on a Hyper-V switch).
    /// flip: `choose_ip` taking `routed.first()` first → fails at "the Wi-Fi";
    /// its last fallback ignoring `tunnels` → fails at "switch".
    #[test]
    fn the_share_address_prefers_the_lan_over_a_tunnel() {
        let tunnel = Ipv4Addr::new(10, 64, 0, 2);
        let wifi = Ipv4Addr::new(192, 168, 1, 20);
        let wsl = Ipv4Addr::new(172, 20, 0, 1);
        let lan = |lan: &[Ipv4Addr], tunnels: &[Ipv4Addr]| Adapters {
            lan: lan.to_vec(),
            tunnels: tunnels.to_vec(),
        };
        assert_eq!(
            choose_ip(&[tunnel, tunnel], &lan(&[wifi], &[])),
            Some(wifi),
            "the Wi-Fi"
        );
        assert_eq!(
            choose_ip(&[tunnel], &lan(&[], &[])),
            Some(tunnel),
            "no adapter list"
        );
        assert_eq!(
            choose_ip(&[tunnel, wifi], &lan(&[wsl, wifi], &[])),
            Some(wifi),
            "routed LAN"
        );
        assert_eq!(
            choose_ip(&[tunnel, wifi], &lan(&[], &[tunnel])),
            Some(wifi),
            "switch"
        );
        assert_eq!(choose_ip(&[], &lan(&[], &[])), None);
    }

    /// Tunnels and the virtual adapters of VPNs and VMs are told from a real
    /// Wi-Fi or Ethernet adapter by name.
    #[test]
    fn virtual_adapters_are_told_by_name() {
        assert!(virtual_adapter("TAP-Windows Adapter V9"));
        assert!(virtual_adapter("Hyper-V Virtual Ethernet Adapter"));
        assert!(virtual_adapter("WireGuard Tunnel"));
        assert!(!virtual_adapter("Intel(R) Wi-Fi 6E AX211 160MHz"));
        assert!(!virtual_adapter("Realtek PCIe GbE Family Controller"));
        assert!(virtual_interface("utun3"));
        assert!(virtual_interface("docker0"));
        assert!(virtual_interface("wg0"));
        // A VM's switch can hold the host's LAN address; a VPN's adapter cannot.
        assert!(!tunnel_adapter("Hyper-V Virtual Ethernet Adapter"));
        assert!(tunnel_adapter("TAP-Windows Adapter V9"));
        assert!(tunnel_interface("utun3") && !tunnel_interface("docker0"));
        assert!(!virtual_interface("en0"));
        assert!(!virtual_interface("wlan0"));
        assert!(!virtual_interface("eth0"));
    }
}
