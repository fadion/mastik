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

/// `body` read whole, refused past `max` bytes as they arrive *decoded*.
///
/// `ureq`'s `limit` counts wire bytes and its gzip decoder sits over that
/// limit, so a few MB of deflated zeros would otherwise inflate to gigabytes,
/// and a failed allocation aborts.
pub(crate) fn read_capped(body: &mut ureq::Body, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    body.with_config()
        .limit(max)
        .reader()
        .take(max.saturating_add(1))
        .read_to_end(&mut out)?;
    if out.len() as u64 > max {
        return Err(std::io::Error::other(format!(
            "the answer is larger than {max} bytes"
        )));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gzip stream inflating to `1 + 258 * runs` zero bytes, from a few bytes
    /// per run: one fixed-Huffman block of a literal 0 then length-258,
    /// distance-1 matches, with its CRC right so a whole read succeeds.
    fn gzip_zeros(runs: usize) -> Vec<u8> {
        let (mut bits, mut acc, mut n) = (Vec::new(), 0u32, 0u32);
        let mut put = |value: u32, len: u32, msb_first: bool| {
            for i in 0..len {
                let bit = match msb_first {
                    true => (value >> (len - 1 - i)) & 1,
                    false => (value >> i) & 1,
                };
                acc |= bit << n;
                n += 1;
                if n == 8 {
                    bits.push(acc as u8);
                    (acc, n) = (0, 0);
                }
            }
        };
        put(1, 1, false); // BFINAL
        put(1, 2, false); // BTYPE: fixed Huffman
        put(0x30, 8, true); // literal 0
        for _ in 0..runs {
            put(0xC5, 8, true); // length code 285: 258
            put(0, 5, true); // distance code 0: 1
        }
        put(0, 7, true); // end of block
        put(0, 7, false); // flush the last byte
        let size = 1 + 258 * runs;
        let mut crc = 0xFFFF_FFFFu32;
        for _ in 0..size {
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        out.extend_from_slice(&bits);
        out.extend_from_slice(&(!crc).to_le_bytes());
        out.extend_from_slice(&(size as u32).to_le_bytes());
        out
    }

    /// A loopback server answering one request with `body` gzip-encoded.
    fn serve_gzip(body: Vec<u8>) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut req = [0u8; 4096];
            let _ = s.read(&mut req);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(&body);
        });
        format!("http://{addr}/")
    }

    /// The cap counts decoded bytes: a small gzip body inflating past it is
    /// refused, and one inside it reads whole.
    /// flip: `read_capped` without its length check → fails at "refused past
    /// the cap", the 2 MB arriving from ~13 KB on the wire. The `take` only
    /// bounds what is held; no test sees it.
    #[test]
    fn a_gzip_answer_is_capped_by_what_it_inflates_to() {
        let get = |runs: usize, max: u64| {
            let url = serve_gzip(gzip_zeros(runs));
            let mut resp = agent(Deadlines::STANDARD, false).get(&url).call().unwrap();
            read_capped(resp.body_mut(), max)
        };
        let small = get(100, 1 << 20).expect("a body inside the cap reads whole");
        assert_eq!(small.len(), 1 + 258 * 100, "fixture: it inflates");
        assert!(get(8000, 1 << 20).is_err(), "refused past the cap");
    }
}
