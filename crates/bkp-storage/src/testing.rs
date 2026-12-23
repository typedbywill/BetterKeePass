//! Servidor WebDAV de brincadeira para testes (feature `testing`).
#![allow(clippy::missing_panics_doc)]

use std::{
    collections::HashMap,
    fmt::Write as _,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use base64::Engine as _;
use secrecy::SecretString;

use crate::{WebDav, WebDavConfig};

#[derive(Default)]
pub struct State {
    pub files: HashMap<String, (Vec<u8>, u64)>,
    pub counter: u64,
}

/// Servidor WebDAV mínimo em memória, só para testes (ETag, If-Match, PROPFIND, MOVE, auth).
pub struct MockWebDav {
    pub port: u16,
    pub state: Arc<Mutex<State>>,
    /// Quando `true`, fecha as conexões sem responder (simula rede caída).
    pub down: Arc<AtomicBool>,
}

pub const USER: &str = "ana";
pub const PASS: &str = "app-pass";

impl MockWebDav {
    #[must_use]
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(State::default()));
        let down = Arc::new(AtomicBool::new(false));
        let (st, dn) = (Arc::clone(&state), Arc::clone(&down));
        thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                if dn.load(Ordering::SeqCst) {
                    drop(conn); // rede caída: fecha sem responder
                    continue;
                }
                let st = Arc::clone(&st);
                thread::spawn(move || handle(conn, &st));
            }
        });
        Self { port, state, down }
    }

    #[must_use]
    pub fn url(&self, name: &str) -> String {
        format!("http://127.0.0.1:{}/dav/{name}", self.port)
    }

    pub fn put_direct(&self, name: &str, bytes: Vec<u8>) {
        let mut s = self.state.lock().unwrap();
        s.counter += 1;
        let etag = s.counter;
        s.files.insert(format!("/dav/{name}"), (bytes, etag));
    }

    #[must_use]
    pub fn get_direct(&self, name: &str) -> Option<Vec<u8>> {
        self.state
            .lock()
            .unwrap()
            .files
            .get(&format!("/dav/{name}"))
            .map(|f| f.0.clone())
    }

    #[must_use]
    pub fn webdav(&self, name: &str) -> WebDav {
        WebDav::new(&WebDavConfig {
            url: self.url(name),
            username: USER.into(),
            password: SecretString::from(PASS.to_owned()),
            allow_insecure_http: false, // loopback é permitido
        })
        .unwrap()
    }
}

#[allow(clippy::too_many_lines)]
fn handle(mut conn: TcpStream, state: &Mutex<State>) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        let n = conn.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap().split(' ');
    let (method, path) = (
        first.next().unwrap().to_owned(),
        first.next().unwrap().to_owned(),
    );
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    while buf.len() < head_end + len {
        let n = conn.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = buf[head_end..head_end + len].to_vec();

    let expected = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{USER}:{PASS}"))
    );
    let mut resp_headers: Vec<(String, String)> = Vec::new();
    let mut resp_body: Vec<u8> = Vec::new();
    let mut head_only = method == "HEAD";

    let status = if headers.get("authorization").is_none_or(|h| *h != expected) {
        401
    } else {
        let mut s = state.lock().unwrap();
        match method.as_str() {
            "HEAD" | "GET" => match s.files.get(&path) {
                Some((data, etag)) => {
                    resp_headers.push(("ETag".into(), format!("\"{etag}\"")));
                    resp_headers.push(("Content-Length".into(), data.len().to_string()));
                    if method == "GET" {
                        resp_body.clone_from(data);
                    }
                    200
                }
                None => 404,
            },
            "PUT" => {
                let existing = s.files.get(&path).map(|f| f.1);
                let ok = match (headers.get("if-match"), headers.get("if-none-match")) {
                    (Some(m), _) => existing.is_some_and(|e| format!("\"{e}\"") == *m),
                    (_, Some(n)) if n == "*" => existing.is_none(),
                    _ => true,
                };
                if ok {
                    s.counter += 1;
                    let etag = s.counter;
                    s.files.insert(path.clone(), (body, etag));
                    resp_headers.push(("ETag".into(), format!("\"{etag}\"")));
                    201
                } else {
                    412
                }
            }
            "PROPFIND" => {
                let dir = path.trim_end_matches('/').to_owned();
                let mut xml =
                    String::from("<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\">");
                for key in s.files.keys() {
                    if key.rsplit_once('/').is_some_and(|(p, _)| p == dir) {
                        let _ = write!(xml, "<d:response><d:href>{key}</d:href></d:response>");
                    }
                }
                xml.push_str("</d:multistatus>");
                resp_body = xml.into_bytes();
                resp_headers.push(("Content-Type".into(), "application/xml".into()));
                head_only = false;
                207
            }
            "MOVE" => {
                let dest = headers.get("destination").cloned().unwrap_or_default();
                let dest_path = dest
                    .split_once("//")
                    .and_then(|(_, r)| r.find('/').map(|i| r[i..].to_owned()));
                match (s.files.remove(&path), dest_path) {
                    (Some(f), Some(d)) => {
                        s.files.insert(d, f);
                        201
                    }
                    _ => 404,
                }
            }
            _ => 405,
        }
    };

    let mut out = format!("HTTP/1.1 {status} X\r\nConnection: close\r\n");
    if !resp_headers.iter().any(|(k, _)| k == "Content-Length") {
        let _ = write!(out, "Content-Length: {}\r\n", resp_body.len());
    }
    for (k, v) in &resp_headers {
        let _ = write!(out, "{k}: {v}\r\n");
    }
    out.push_str("\r\n");
    let _ = conn.write_all(out.as_bytes());
    if !head_only {
        let _ = conn.write_all(&resp_body);
    }
}
