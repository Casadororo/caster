//! [`CanaryServer`]: a local HTTP/1.1 server that stands in for a vendor endpoint and records every request
//! (architecture §17, "Secrets").
//!
//! It listens on `127.0.0.1` on a free port and answers each connection once, then closes it. Requests are
//! parsed far enough to record the method, the path, the headers and the body (by `Content-Length` or chunked
//! encoding). The server runs on one background thread and stops when it is dropped. It only listens: it never
//! opens a connection itself.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// The largest request head the server reads.
const MAX_HEAD: usize = 64 * 1024;
/// The largest request body the server records.
const MAX_BODY: usize = 16 * 1024 * 1024;
/// How long a connection may stay silent.
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// How often the accept loop checks for shutdown.
const POLL: Duration = Duration::from_millis(5);

/// One request the canary server received.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RecordedRequest {
    /// The first value of a header, by case-insensitive name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The method, path, headers and body as one lossy string, for asserting that a canary is absent from
    /// everything the server saw.
    pub fn to_text(&self) -> String {
        let mut s = format!("{} {}\n", self.method, self.path);
        for (k, v) in &self.headers {
            s.push_str(&format!("{k}: {v}\n"));
        }
        s.push('\n');
        s.push_str(&String::from_utf8_lossy(&self.body));
        s
    }
}

/// What the server answers to every request.
#[derive(Debug, Clone)]
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

#[derive(Debug, Default)]
struct Shared {
    stop: AtomicBool,
    requests: Mutex<Vec<RecordedRequest>>,
}

/// A local HTTP server standing in for a vendor, recording every request, for proving that a token never leaks
/// (used with the `canary-endpoint` features).
#[derive(Debug)]
pub struct CanaryServer {
    addr: SocketAddr,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl CanaryServer {
    /// Answers every request with `status` and `body` (as `application/json`).
    pub fn start(status: u16, body: &str) -> Self {
        Self::serve(Reply {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.to_string(),
        })
    }

    /// Answers every request with a 302 to `location`.
    pub fn redirecting(location: &str) -> Self {
        Self::serve(Reply {
            status: 302,
            headers: vec![
                ("Location".into(), location.to_string()),
                ("Content-Type".into(), "text/plain".into()),
            ],
            body: "redirect".into(),
        })
    }

    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// The address the server listens on.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Every request received so far, in arrival order.
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.shared.requests.lock().map(|r| r.clone()).unwrap_or_default()
    }

    /// Whether `needle` occurs in any recorded request (method, path, headers or body).
    pub fn saw(&self, needle: &str) -> bool {
        self.requests().iter().any(|r| r.to_text().contains(needle))
    }

    fn serve(reply: Reply) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind the canary server to a local port");
        listener
            .set_nonblocking(true)
            .expect("make the canary listener non-blocking");
        let addr = listener.local_addr().expect("canary server address");
        let shared = Arc::new(Shared::default());
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("canary-server".into())
            .spawn(move || accept_loop(&listener, &worker, &reply))
            .expect("start the canary server thread");
        Self {
            addr,
            shared,
            thread: Some(thread),
        }
    }
}

impl Drop for CanaryServer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn accept_loop(listener: &TcpListener, shared: &Shared, reply: &Reply) {
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => handle(stream, shared, reply),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(POLL),
            Err(_) => std::thread::sleep(POLL),
        }
    }
}

/// Reads one request, records it, answers it and closes the connection. A malformed request gets a 400 and is
/// not recorded. The request is recorded before the answer is written, so a client that has read the answer
/// always finds its request in [`CanaryServer::requests`].
fn handle(stream: TcpStream, shared: &Shared, reply: &Reply) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let (status, headers, body) = match read_request(&mut reader) {
        Some(req) => {
            if let Ok(mut all) = shared.requests.lock() {
                all.push(req);
            }
            (reply.status, reply.headers.clone(), reply.body.clone())
        }
        None => (400, Vec::new(), "bad request".to_string()),
    };
    let mut head = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (k, v) in &headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()));
    let _ = writer.write_all(head.as_bytes());
    let _ = writer.write_all(body.as_bytes());
    let _ = writer.flush();
    let _ = writer.shutdown(std::net::Shutdown::Both);
}

/// Parses an HTTP/1.1 request: the request line, the headers and the body.
pub(crate) fn read_request(reader: &mut impl BufRead) -> Option<RecordedRequest> {
    let mut head_len = 0usize;
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    head_len += line.len();
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    parts.next().filter(|v| v.starts_with("HTTP/"))?;
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).ok()? == 0 {
            return None;
        }
        head_len += h.len();
        if head_len > MAX_HEAD {
            return None;
        }
        let h = h.trim_end_matches(['\r', '\n']);
        if h.is_empty() {
            break;
        }
        let (k, v) = h.split_once(':')?;
        headers.push((k.trim().to_string(), v.trim().to_string()));
    }
    let find = |name: &str| {
        headers
            .iter()
            .find(|(k, _): &&(String, String)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    };
    let body = if find("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked")) {
        read_chunked(reader)?
    } else {
        let len: usize = find("content-length").map_or(Some(0), |v| v.parse().ok())?;
        if len > MAX_BODY {
            return None;
        }
        let mut body = vec![0; len];
        reader.read_exact(&mut body).ok()?;
        body
    };
    Some(RecordedRequest {
        method,
        path,
        headers,
        body,
    })
}

fn read_chunked(reader: &mut impl BufRead) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let mut size_line = String::new();
        reader.read_line(&mut size_line).ok()?;
        let size_hex = size_line.trim().split(';').next()?.trim();
        let size = usize::from_str_radix(size_hex, 16).ok()?;
        if size == 0 {
            // Trailers, up to the blank line.
            loop {
                let mut t = String::new();
                if reader.read_line(&mut t).ok()? == 0 || t.trim().is_empty() {
                    return Some(body);
                }
            }
        }
        if body.len() + size > MAX_BODY {
            return None;
        }
        let start = body.len();
        body.resize(start + size, 0);
        reader.read_exact(&mut body[start..]).ok()?;
        let mut crlf = String::new();
        reader.read_line(&mut crlf).ok()?;
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        307 => "Temporary Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canary_parses_content_length_and_chunked_bodies() {
        let raw = b"POST /v1/x HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer t\r\nContent-Length: 5\r\n\r\nhello";
        let r = read_request(&mut &raw[..]).unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/v1/x"));
        assert_eq!(r.header("authorization"), Some("Bearer t"));
        assert_eq!(r.body, b"hello");

        let raw = b"PUT / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n";
        let r = read_request(&mut &raw[..]).unwrap();
        assert_eq!(r.body, b"abcde");
    }

    #[test]
    fn canary_rejects_malformed_requests() {
        assert!(read_request(&mut &b"garbage\r\n\r\n"[..]).is_none());
        assert!(read_request(&mut &b"GET / HTTP/1.1\r\nno-colon\r\n\r\n"[..]).is_none());
        assert!(read_request(&mut &b"GET / HTTP/1.1\r\nContent-Length: 9\r\n\r\nabc"[..]).is_none());
    }

    #[test]
    fn canary_request_text_holds_every_part() {
        let r = RecordedRequest {
            method: "GET".into(),
            path: "/p".into(),
            headers: vec![("X-Token".into(), "canary-123".into())],
            body: b"body".to_vec(),
        };
        let t = r.to_text();
        assert!(t.contains("GET /p") && t.contains("X-Token: canary-123") && t.ends_with("body"));
    }
}
