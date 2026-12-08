//! The share's server: the phones it knows, binding and stopping a [`Share`], and
//! answering the page, the document, the version stream and each phone's report.

use super::*;

/// How often a quiet stream is written to, so a phone that slept is noticed.
pub(super) const HEARTBEAT: Duration = Duration::from_secs(10);
/// How long a phone that stopped listening stays in the list, greyed, waiting
/// to wake before it is dropped.
pub(super) const FORGET: Duration = Duration::from_secs(60);
/// How long a phone's browser waits before it reconnects a dropped stream.
pub(super) const RETRY_MS: u32 = 1000;
/// The longest request head and body read; anything longer is refused.
pub(super) const MAX_HEAD: usize = 8 * 1024;
pub(super) const MAX_BODY: usize = 4 * 1024;
/// How long a connection may take to send its request or take one write.
pub(super) const IO_WAIT: Duration = Duration::from_secs(5);
/// The most a reply hands the socket in one write, so [`IO_WAIT`] bounds each
/// piece's progress rather than the whole body: Winsock can fail a blocking
/// send that outlasts the timeout whole, rather than return what it sent.
pub(super) const PIECE: usize = 64 * 1024;

/// A phone following the share.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Phone {
    /// The id its page chose as it loaded.
    pub(super) id: String,
    /// What its browser says it is, at its coarsest: *Android · Chrome*.
    pub(crate) name: String,
    /// The frame it shows, by name, as it last reported.
    pub(crate) screen: String,
    /// Its stream is open; a phone that sleeps closes it.
    pub(crate) live: bool,
    /// When it was last heard, for [`FORGET`].
    pub(super) seen: Instant,
}

/// What the share serves, and who follows it.
pub(super) struct Shared {
    token: String,
    /// The page as it was written, for the version it carries.
    page: Arc<Vec<u8>>,
    /// The version `page` was written for: a phone whose page is older missed
    /// a reload while its stream was down, and is told to load again.
    page_version: u64,
    /// The document's current version, saved, and its number.
    doc: Arc<Vec<u8>>,
    version: u64,
    pub(super) phones: Vec<Phone>,
    /// Each phone's open stream of versions, by its id.
    streams: Vec<(String, TcpStream)>,
}

impl Shared {
    /// Write `data` as an event to every stream, closing the ones that fail.
    pub(super) fn send(&mut self, data: &str) {
        let line = format!("data: {data}\n\n");
        self.write_all(line.as_bytes());
    }

    pub(super) fn write_all(&mut self, bytes: &[u8]) {
        let mut gone = Vec::new();
        self.streams.retain_mut(|(id, s)| {
            let ok = s.write_all(bytes).and_then(|()| s.flush()).is_ok();
            if !ok {
                gone.push(id.clone());
            }
            ok
        });
        for id in gone {
            self.went_quiet(&id);
        }
    }

    /// The phone `id`, made when first heard from, named by `agent`.
    pub(super) fn phone(&mut self, id: &str, agent: &str) -> &mut Phone {
        let at = match self.phones.iter().position(|p| p.id == id) {
            Some(at) => at,
            None => {
                self.phones.push(Phone {
                    id: id.to_string(),
                    name: browser_name(agent),
                    screen: String::new(),
                    live: false,
                    seen: Instant::now(),
                });
                self.phones.len() - 1
            }
        };
        let p = &mut self.phones[at];
        p.seen = Instant::now();
        p
    }

    /// `id`'s stream closed: greyed unless another of its streams is open, and
    /// kept for [`FORGET`] from now, however long it sat quiet on one screen.
    pub(super) fn went_quiet(&mut self, id: &str) {
        let open = self.streams.iter().any(|(s, _)| s == id);
        if let Some(p) = self.phones.iter_mut().find(|p| p.id == id) {
            if p.live && !open {
                p.seen = Instant::now();
            }
            p.live = open;
        }
    }
}

/// Why sharing could not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// No private-network address: the computer is on no network, or only a
    /// public one, which the share never listens on.
    NoNetwork,
    /// The address would not take a listener; the system's words.
    Bind(String),
}

/// A share running: its address, and the thread answering it.
pub(crate) struct Share {
    pub(super) shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    /// The page's address, as the QR code and the link give it.
    pub(crate) url: String,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Share {
    /// Start sharing `page` (written for `version`) and `doc` (that version)
    /// on `ip`: this computer's private-network address ([`local_ip`]), or
    /// loopback in a test. `wake` is called from the share's threads when the
    /// phones change, to repaint the card.
    pub(crate) fn start_on(
        ip: IpAddr,
        page: Vec<u8>,
        doc: Vec<u8>,
        version: u64,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Share, Refused> {
        let listener =
            TcpListener::bind(SocketAddr::new(ip, 0)).map_err(|e| Refused::Bind(e.to_string()))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| Refused::Bind(e.to_string()))?;
        let port = listener
            .local_addr()
            .map_err(|e| Refused::Bind(e.to_string()))?
            .port();
        let token = token();
        let url = format!("http://{ip}:{port}/{token}/");
        let shared = Arc::new(Mutex::new(Shared {
            token,
            page: Arc::new(page),
            page_version: version,
            doc: Arc::new(doc),
            version,
            phones: Vec::new(),
            streams: Vec::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let thread = {
            let (shared, stop) = (shared.clone(), stop.clone());
            std::thread::Builder::new()
                .name("phone-share".into())
                .spawn(move || serve(listener, shared, stop, wake))
                .map_err(|e| Refused::Bind(e.to_string()))?
        };
        Ok(Share {
            shared,
            stop,
            url,
            thread: Some(thread),
        })
    }

    /// The phones following, in the order they came; a quiet one stays a
    /// minute before it goes.
    pub(crate) fn phones(&self) -> Vec<Phone> {
        let mut s = lock(&self.shared);
        s.phones.retain(|p| p.live || p.seen.elapsed() < FORGET);
        s.phones.clone()
    }

    /// Hand the phones `doc` as version `version`: each fetches it and plays it
    /// where it is.
    pub(crate) fn publish(&self, doc: Vec<u8>, version: u64) {
        let mut s = lock(&self.shared);
        s.doc = Arc::new(doc);
        s.version = version;
        s.send(&version.to_string());
    }

    /// Hand the phones a new page (written for `version`, with `doc`) and have
    /// them load it: what a document needing new fonts takes.
    pub(crate) fn reload(&self, page: Vec<u8>, doc: Vec<u8>, version: u64) {
        let mut s = lock(&self.shared);
        s.page = Arc::new(page);
        s.page_version = version;
        s.doc = Arc::new(doc);
        s.version = version;
        s.send("reload");
    }
}

impl Drop for Share {
    /// Stop: the phones are told, so each dims its last frame, and the port
    /// closes.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub(super) fn lock(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The accept loop: each allowed connection answered on a thread of its own,
/// the streams kept warm, until `stop`.
pub(super) fn serve(
    listener: TcpListener,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    wake: Arc<dyn Fn() + Send + Sync>,
) {
    let mut beat = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, peer)) => {
                if !allowed(peer.ip()) {
                    continue;
                }
                let (shared, wake) = (shared.clone(), wake.clone());
                let _ = std::thread::Builder::new()
                    .name("phone-share-request".into())
                    .spawn(move || answer(stream, &shared, &*wake));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
        if beat.elapsed() >= HEARTBEAT {
            beat = Instant::now();
            let mut s = lock(&shared);
            let before: Vec<bool> = s.phones.iter().map(|p| p.live).collect();
            s.write_all(b": beat\n\n");
            let after: Vec<bool> = s.phones.iter().map(|p| p.live).collect();
            drop(s);
            if before != after {
                wake();
            }
        }
    }
    let mut s = lock(&shared);
    s.send("stop");
    for (_, st) in s.streams.drain(..) {
        let _ = st.shutdown(std::net::Shutdown::Both);
    }
}

/// One request read off `stream`.
#[derive(Debug, PartialEq)]
pub(super) struct Request {
    method: String,
    pub(super) path: String,
    pub(super) query: String,
    pub(super) agent: String,
    body: Vec<u8>,
}

/// The request on `stream`: its line, the headers it needs, and a body of at
/// most [`MAX_BODY`]. `None` for anything malformed or too long.
pub(super) fn read_request(stream: &mut impl Read) -> Option<Request> {
    let mut reader = BufReader::new(stream.take((MAX_HEAD + MAX_BODY) as u64));
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut words = line.split_whitespace();
    let method = words.next()?.to_string();
    let target = words.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let (path, query) = (path.to_string(), query.to_string());
    let (mut length, mut agent, mut head) = (0usize, String::new(), line.len());
    loop {
        let mut h = String::new();
        let n = reader.read_line(&mut h).ok()?;
        head += n;
        if n == 0 || head > MAX_HEAD {
            return None;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        let (name, value) = h.split_once(':')?;
        match name.trim().to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().ok()?,
            "user-agent" => agent = value.trim().to_string(),
            _ => {}
        }
    }
    if length > MAX_BODY {
        return None;
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        path,
        query,
        agent,
        body,
    })
}

/// Answer one connection.
pub(super) fn answer(
    mut stream: TcpStream,
    shared: &Mutex<Shared>,
    wake: &(dyn Fn() + Send + Sync),
) {
    // An accepted socket may inherit the listener's non-blocking mode.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(IO_WAIT));
    let _ = stream.set_write_timeout(Some(IO_WAIT));
    let Some(req) = read_request(&mut stream) else {
        let _ = reply(&mut stream, "400 Bad Request", "text/plain", b"");
        return;
    };
    let token = lock(shared).token.clone();
    let rest = req
        .path
        .strip_prefix('/')
        .and_then(|p| p.strip_prefix(token.as_str()));
    let _ = match (req.method.as_str(), rest) {
        ("GET", Some("")) => {
            let head = format!(
                "HTTP/1.1 301 Moved Permanently\r\nLocation: /{token}/\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(head.as_bytes())
        }
        ("GET", Some("/")) => {
            let page = lock(shared).page.clone();
            reply(&mut stream, "200 OK", "text/html; charset=utf-8", &page)
        }
        ("GET", Some("/doc")) => {
            let doc = lock(shared).doc.clone();
            reply(&mut stream, "200 OK", "application/octet-stream", &doc)
        }
        ("GET", Some("/events")) => {
            let id = query_value(&req.query, "id").unwrap_or_default();
            if id.is_empty() || id.len() > 64 {
                reply(&mut stream, "400 Bad Request", "text/plain", b"")
            } else {
                let page = query_value(&req.query, "page").and_then(|v| v.parse().ok());
                listen(stream, shared, &id, page, &req.agent);
                wake();
                Ok(())
            }
        }
        ("POST", Some("/status")) => {
            if let Some((id, screen)) = status(&req.body) {
                let mut s = lock(shared);
                s.phone(&id, &req.agent).screen = screen;
                drop(s);
                wake();
            }
            reply(&mut stream, "204 No Content", "text/plain", b"")
        }
        _ => reply(&mut stream, "404 Not Found", "text/plain", b""),
    };
}

/// Open `id`'s stream of versions on `stream`, starting with the current one,
/// or with `reload` when the phone's `page` is older than the one served (it
/// slept through a reload). `retry:` shortens the browser's reconnect wait
/// (3–5 s by default) after a phone sleeps or its Wi-Fi blips.
pub(super) fn listen(
    mut stream: TcpStream,
    shared: &Mutex<Shared>,
    id: &str,
    page: Option<u64>,
    agent: &str,
) {
    let mut s = lock(shared);
    let first = match page {
        Some(page) if page < s.page_version => "reload".to_string(),
        _ => s.version.to_string(),
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\
         Cache-Control: no-store\r\nConnection: keep-alive\r\n\r\n\
         retry: {RETRY_MS}\n\ndata: {first}\n\n"
    );
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    s.phone(id, agent).live = true;
    s.streams.push((id.to_string(), stream));
}

/// A whole response with a body, written a [`PIECE`] at a time.
pub(super) fn reply(
    stream: &mut impl Write,
    status: &str,
    kind: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    for piece in body.chunks(PIECE) {
        stream.write_all(piece)?;
    }
    stream.flush()
}

/// `name`'s value in a query string, undecoded beyond `%2D`-free ids.
pub(super) fn query_value(query: &str, name: &str) -> Option<String> {
    query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

/// A status report's phone id and screen name.
pub(super) fn status(body: &[u8]) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    let id = v.get("id")?.as_str()?.to_string();
    let screen = v.get("screen")?.as_str()?.chars().take(200).collect();
    (!id.is_empty() && id.len() <= 64).then_some((id, screen))
}

/// A share's token: 128 random bits as 22 letters and digits, new each share,
/// so an old link or a photo of the code is dead.
pub(super) fn token() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut n = (u128::from(crate::infra::ids::random_actor()) << 64)
        | u128::from(crate::infra::ids::random_actor());
    (0..22)
        .map(|_| {
            let c = ALPHABET[(n % 62) as usize] as char;
            n /= 62;
            c
        })
        .collect()
}

/// A browser named at its coarsest from its user agent: the device, then the
/// browser, *Android · Chrome*, *iPhone · Safari*.
pub(crate) fn browser_name(agent: &str) -> String {
    let device = if agent.contains("iPhone") {
        "iPhone"
    } else if agent.contains("iPad") {
        "iPad"
    } else if agent.contains("Android") {
        "Android"
    } else if agent.contains("Windows") {
        "Windows"
    } else if agent.contains("Mac OS X") || agent.contains("Macintosh") {
        "Mac"
    } else if agent.contains("Linux") {
        "Linux"
    } else {
        "Phone"
    };
    let browser = if agent.contains("Edg") {
        "Edge"
    } else if agent.contains("Firefox") || agent.contains("FxiOS") {
        "Firefox"
    } else if agent.contains("SamsungBrowser") {
        "Samsung Internet"
    } else if agent.contains("Chrome") || agent.contains("CriOS") {
        "Chrome"
    } else if agent.contains("Safari") {
        "Safari"
    } else {
        return device.to_string();
    };
    format!("{device} · {browser}")
}
