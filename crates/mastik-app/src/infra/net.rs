//! The HTTP agent the app's own requests go through, with deadlines on it.

use std::time::Duration;

/// The deadlines an [`agent`] holds every request to. `ureq`'s own default has
/// none, so a stalled server would hold a worker for the session.
#[derive(Clone, Copy)]
pub(crate) struct Deadlines {
    connect: Duration,
    recv_response: Duration,
    /// `None` leaves the body bounded by `global` alone.
    recv_body: Option<Duration>,
    global: Duration,
}

impl Deadlines {
    /// The fonts' and the assets' deadlines.
    ///
    /// The global deadline is not redundant: `timeout_connect` covers a blackholed SYN,
    /// `timeout_recv_body` a body that stops, and `timeout_global` a peer dribbling a
    /// byte at a time. The values are generous (a CJK subset is megabytes); what
    /// matters is that they are finite.
    pub(crate) const STANDARD: Self = Self {
        connect: Duration::from_secs(15),
        recv_response: Duration::from_secs(30),
        recv_body: Some(Duration::from_secs(60)),
        global: Duration::from_secs(120),
    };

    /// A Figma file fetch's deadlines.
    pub(crate) const LONG: Self = Self {
        connect: Duration::from_secs(15),
        recv_response: Duration::from_secs(120),
        recv_body: None,
        global: Duration::from_secs(600),
    };
}

/// An agent holding every request to `d`; `status_as_error` is `ureq`'s
/// `http_status_as_error`.
pub(crate) fn agent(d: Deadlines, status_as_error: bool) -> ureq::Agent {
    ureq::config::Config::builder()
        .timeout_connect(Some(d.connect))
        .timeout_recv_response(Some(d.recv_response))
        .timeout_recv_body(d.recv_body)
        .timeout_global(Some(d.global))
        .http_status_as_error(status_as_error)
        .build()
        .new_agent()
}
