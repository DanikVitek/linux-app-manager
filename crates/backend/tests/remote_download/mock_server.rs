//! Lightweight local HTTP/1.1 test server emulating a remote package host.
//!
//! Binds an ephemeral loopback port (`127.0.0.1:0`) and serves configurable
//! responses (valid archives, redirects, chunked transfers, HTTP error
//! statuses, and truncated responses) while recording per-path request counts.
//!
//! Wire framing follows:
//! - HTTP Semantics: [RFC 9110](https://www.rfc-editor.org/rfc/rfc9110.html)
//! - HTTP/1.1 Message Syntax and Routing: [RFC 9112](https://www.rfc-editor.org/rfc/rfc9112.html)

use core::net::SocketAddr;
use core::sync::atomic::{
    self,
    AtomicBool,
};
use core::time::Duration;
use std::io::{
    Read as _,
    Write as _,
};
use std::net::{
    TcpListener,
    TcpStream,
};
use std::sync::Arc;
use std::thread::{
    self,
    JoinHandle,
};

use hashbrown::HashMap;
use parking_lot::{
    Mutex,
    RwLock,
};

/// Ephemeral loopback bind address (`127.0.0.1`, OS-assigned free port).
const LOOPBACK_EPHEMERAL_ADDR: &str = "127.0.0.1:0";

/// Per-connection read/write timeout so a misbehaving test cannot hang CI.
const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(5);

/// Initial capacity for buffering an incoming HTTP/1.1 request header block.
const INITIAL_REQUEST_HEADER_CAPACITY: usize = 1024;

/// Chunk size read per `TcpStream::read` call when parsing request headers.
const REQUEST_READ_BUFFER_BYTES: usize = 512;

/// Upper bound on incoming request header bytes to prevent unbounded buffering.
const MAX_REQUEST_HEADER_BYTES: usize = 16 * 1024;

/// HTTP/1.1 line terminator (`CR LF`,
/// [RFC 9112 §2.1](https://www.rfc-editor.org/rfc/rfc9112.html#section-2.1)).
const CRLF: &str = "\r\n";

/// Empty-line sequence (`CR LF CR LF`) marking the end of an HTTP/1.1 header
/// section ([RFC 9112 §2.1](https://www.rfc-editor.org/rfc/rfc9112.html#section-2.1)).
const HEADER_TERMINATOR: &[u8] = b"\r\n\r\n";

/// Zero-length chunk terminator ending a `Transfer-Encoding: chunked` body
/// ([RFC 9112 §7.1](https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1)).
const CHUNKED_TERMINATOR: &[u8] = b"0\r\n\r\n";

/// HTTP status codes used by [`MockResponse`]
/// ([RFC 9110 §15](https://www.rfc-editor.org/rfc/rfc9110.html#section-15)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpStatus {
    /// [RFC 9110 §15.3.1](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.3.1) — `200 OK`.
    Ok,
    /// [RFC 9110 §15.4.3](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.4.3) — `302 Found`.
    Found,
    /// [RFC 9110 §15.5.4](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.5.4) — `403 Forbidden`.
    Forbidden,
    /// [RFC 9110 §15.5.5](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.5.5) — `404 Not Found`.
    NotFound,
    /// [RFC 9110 §15.6.1](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.6.1) — `500 Internal Server Error`.
    InternalServerError,
}

impl HttpStatus {
    /// Numeric three-digit HTTP status code.
    #[must_use]
    pub const fn code(self) -> u16 {
        match self {
            Self::Ok => 200,
            Self::Found => 302,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::InternalServerError => 500,
        }
    }

    /// Standard HTTP/1.1 reason phrase paired with [`Self::code`].
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Found => "Found",
            Self::Forbidden => "Forbidden",
            Self::NotFound => "Not Found",
            Self::InternalServerError => "Internal Server Error",
        }
    }
}

/// Canned HTTP/1.1 response served by [`MockRemoteServer`].
#[derive(Clone)]
pub enum MockResponse {
    /// `200 OK` with an exact `Content-Length` body.
    Ok {
        content_type: &'static str,
        body: Vec<u8>,
    },
    /// Non-2xx status response with a plain-text body.
    Status { status: HttpStatus, body: Vec<u8> },
    /// `302 Found` redirect with a `Location` header
    /// ([RFC 9110 §10.2.2](https://www.rfc-editor.org/rfc/rfc9110.html#section-10.2.2)).
    Redirect { location: String },
    /// Declares `Content-Length: declared_len` but closes the TCP socket after
    /// transmitting only `partial`, emulating a dropped connection mid-transfer.
    Truncated {
        declared_len: usize,
        partial: Vec<u8>,
    },
    /// `200 OK` streamed via `Transfer-Encoding: chunked`
    /// ([RFC 9112 §7.1](https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1)).
    Chunked { chunks: Vec<Vec<u8>> },
}

/// RAII local HTTP/1.1 server that shuts down and joins its listener thread on
/// [`Drop`].
pub struct MockRemoteServer {
    addr: SocketAddr,
    routes: Arc<RwLock<HashMap<String, MockResponse>>>,
    hits: Arc<Mutex<HashMap<String, usize>>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockRemoteServer {
    /// Start a new background HTTP/1.1 server with the given initial path routes.
    pub fn start(initial_routes: impl IntoIterator<Item = (String, MockResponse)>) -> Self {
        let listener =
            TcpListener::bind(LOOPBACK_EPHEMERAL_ADDR).expect("bind ephemeral localhost port");
        let addr = listener.local_addr().expect("read bound socket address");
        let routes = Arc::new(RwLock::new(initial_routes.into_iter().collect()));
        let hits = Arc::new(Mutex::new(HashMap::new()));
        let shutdown = Arc::new(AtomicBool::new(false));

        let handle = thread::spawn({
            let routes = Arc::clone(&routes);
            let hits = Arc::clone(&hits);
            let shutdown = Arc::clone(&shutdown);
            move || {
                for stream in listener.incoming() {
                    if shutdown.load(atomic::Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = stream else {
                        continue;
                    };
                    handle_connection(stream, &routes, &hits);
                }
            }
        });

        Self {
            addr,
            routes,
            hits,
            shutdown,
            handle: Some(handle),
        }
    }

    /// Build the full `http://127.0.0.1:<port><path>` URL for a route.
    #[must_use]
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    /// Install or replace the response served for `path`.
    pub fn set_route(&self, path: impl Into<String>, response: MockResponse) {
        self.routes.write().insert(path.into(), response);
    }

    /// Number of HTTP requests received for `path`.
    #[must_use]
    pub fn hits(&self, path: &str) -> usize {
        self.hits.lock().get(path).copied().unwrap_or(0)
    }

    /// Total number of HTTP requests received across all paths.
    #[must_use]
    pub fn total_hits(&self) -> usize {
        self.hits.lock().values().sum()
    }
}

impl Drop for MockRemoteServer {
    fn drop(&mut self) {
        self.shutdown.store(true, atomic::Ordering::Release);
        // Unblock `TcpListener::incoming()` so the listener thread exits promptly.
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Bind and immediately release an ephemeral localhost port so connecting to the
/// returned address deterministically fails with connection refused.
#[must_use]
pub fn unused_loopback_addr() -> SocketAddr {
    let listener =
        TcpListener::bind(LOOPBACK_EPHEMERAL_ADDR).expect("bind temporary port for closed addr");
    listener
        .local_addr()
        .expect("read temporary port socket address")
}

fn handle_connection(
    mut stream: TcpStream,
    routes: &RwLock<HashMap<String, MockResponse>>,
    hits: &Mutex<HashMap<String, usize>>,
) {
    let _ = stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT));

    let Some(path) = read_request_target(&mut stream) else {
        return;
    };

    *hits.lock().entry(path.clone()).or_insert(0) += 1;

    let response = routes
        .read()
        .get(&path)
        .cloned()
        .unwrap_or_else(|| MockResponse::Status {
            status: HttpStatus::NotFound,
            body: b"not found".to_vec(),
        });

    write_response(&mut stream, response);
}

fn write_response(stream: &mut TcpStream, response: MockResponse) {
    match response {
        MockResponse::Ok { content_type, body } => {
            write_fixed_length_response(stream, HttpStatus::Ok, content_type, body.len(), &body);
        }
        MockResponse::Status { status, body } => {
            write_fixed_length_response(stream, status, "text/plain", body.len(), &body);
        }
        MockResponse::Redirect { location } => {
            let status = HttpStatus::Found;
            let header = format!(
                "HTTP/1.1 {} {}{CRLF}\
                 Location: {location}{CRLF}\
                 Content-Length: 0{CRLF}\
                 Connection: close{CRLF}{CRLF}",
                status.code(),
                status.reason(),
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.flush();
        }
        MockResponse::Truncated {
            declared_len,
            partial,
        } => {
            write_fixed_length_response(
                stream,
                HttpStatus::Ok,
                "application/octet-stream",
                declared_len,
                &partial,
            );
        }
        MockResponse::Chunked { chunks } => {
            let status = HttpStatus::Ok;
            let header = format!(
                "HTTP/1.1 {} {}{CRLF}\
                 Content-Type: application/octet-stream{CRLF}\
                 Transfer-Encoding: chunked{CRLF}\
                 Connection: close{CRLF}{CRLF}",
                status.code(),
                status.reason(),
            );
            let _ = stream.write_all(header.as_bytes());
            for chunk in chunks {
                if chunk.is_empty() {
                    continue;
                }
                let size_line = format!("{:x}{CRLF}", chunk.len());
                let _ = stream.write_all(size_line.as_bytes());
                let _ = stream.write_all(&chunk);
                let _ = stream.write_all(CRLF.as_bytes());
            }
            let _ = stream.write_all(CHUNKED_TERMINATOR);
            let _ = stream.flush();
        }
    }
}

fn write_fixed_length_response(
    stream: &mut TcpStream,
    status: HttpStatus,
    content_type: &str,
    declared_len: usize,
    body: &[u8],
) {
    let header = format!(
        "HTTP/1.1 {} {}{CRLF}\
         Content-Type: {content_type}{CRLF}\
         Content-Length: {declared_len}{CRLF}\
         Connection: close{CRLF}{CRLF}",
        status.code(),
        status.reason(),
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

/// Parse the request-target from the HTTP/1.1 request line
/// (`METHOD <request-target> HTTP/1.1`,
/// [RFC 9112 §3](https://www.rfc-editor.org/rfc/rfc9112.html#section-3)).
fn read_request_target(stream: &mut TcpStream) -> Option<String> {
    let mut buffer = Vec::with_capacity(INITIAL_REQUEST_HEADER_CAPACITY);
    let mut chunk = [0u8; REQUEST_READ_BUFFER_BYTES];
    while buffer.len() < MAX_REQUEST_HEADER_BYTES {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer
            .windows(HEADER_TERMINATOR.len())
            .any(|window| window == HEADER_TERMINATOR)
        {
            break;
        }
    }
    let header_text = str::from_utf8(&buffer).ok()?;
    let request_line = header_text.lines().next()?;
    let request_target = request_line.split_whitespace().nth(1)?;
    Some(request_target.to_owned())
}
