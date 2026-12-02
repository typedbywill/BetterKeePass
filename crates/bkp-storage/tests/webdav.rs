//! WebDAV contra um servidor mínimo em memória (ETag, If-Match, PROPFIND, MOVE, auth, "rede caída").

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
use bkp_core::{NewEntry, Vault};
use bkp_storage::{
    Credentials, OfflineCache, OpenSource, Storage, StorageError, SyncEngine, SyncStatus, WebDav,
    WebDavConfig, WriteOutcome,
};
use secrecy::SecretString;

#[derive(Default)]
struct State {
    files: HashMap<String, (Vec<u8>, u64)>,
    counter: u64,
}

struct Server {
    port: u16,
    state: Arc<Mutex<State>>,
    down: Arc<AtomicBool>,
}

const USER: &str = "ana";
const PASS: &str = "app-pass";

impl Server {
    fn start() -> Self {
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

    fn url(&self, name: &str) -> String {
        format!("http://127.0.0.1:{}/dav/{name}", self.port)
    }

    fn put_direct(&self, name: &str, bytes: Vec<u8>) {
        let mut s = self.state.lock().unwrap();
        s.counter += 1;
        let etag = s.counter;
        s.files.insert(format!("/dav/{name}"), (bytes, etag));
    }

    fn get_direct(&self, name: &str) -> Option<Vec<u8>> {
        self.state.lock().unwrap().files.get(&format!("/dav/{name}")).map(|f| f.0.clone())
    }

    fn webdav(&self, name: &str) -> WebDav {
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
    let (method, path) = (first.next().unwrap().to_owned(), first.next().unwrap().to_owned());
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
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
                let mut xml = String::from("<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\">");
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
                let dest_path = dest.split_once("//").and_then(|(_, r)| r.find('/').map(|i| r[i..].to_owned()));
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

fn creds() -> Credentials {
    Credentials { password: Some(SecretString::from("mestre".to_owned())), keyfile: None }
}

fn entry(title: &str) -> NewEntry {
    NewEntry { title: title.to_owned(), ..NewEntry::default() }
}

fn seed(server: &Server, name: &str) -> Vec<u8> {
    let mut v = Vault::create(Some("Nuvem"));
    v.add_entry(None, entry("Base")).unwrap();
    let bytes = v.save_to_bytes(creds().password, None).unwrap();
    server.put_direct(name, bytes.clone());
    bytes
}

fn titles(v: &Vault) -> Vec<String> {
    v.list(None, true).unwrap().into_iter().map(|e| e.title).collect()
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("bkp-webdav-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn config_validation_and_auth() {
    let bad = |url: &str, insecure| {
        WebDav::new(&WebDavConfig {
            url: url.into(),
            username: "u".into(),
            password: SecretString::from("p".to_owned()),
            allow_insecure_http: insecure,
        })
        .err()
    };
    assert!(matches!(bad("http://nuvem.exemplo.com/dav/c.kdbx", false), Some(StorageError::InvalidConfig(_))));
    assert!(bad("http://nuvem.exemplo.com/dav/c.kdbx", true).is_none());
    assert!(matches!(bad("https://nuvem.exemplo.com/dav/", false), Some(StorageError::InvalidConfig(_))));
    assert!(matches!(bad("ftp://x/c.kdbx", false), Some(StorageError::InvalidConfig(_))));

    let server = Server::start();
    let wrong = WebDav::new(&WebDavConfig {
        url: server.url("c.kdbx"),
        username: USER.into(),
        password: SecretString::from("errada".to_owned()),
        allow_insecure_http: false,
    })
    .unwrap();
    assert!(matches!(wrong.revision(), Err(StorageError::Unauthorized)));
}

#[test]
fn conditional_writes_use_etag() {
    let server = Server::start();
    let dav = server.webdav("c.kdbx");
    assert_eq!(dav.revision().unwrap(), None);

    let WriteOutcome::Written(rev1) = dav.write_if_match(b"v1", None).unwrap() else { panic!("criação") };
    // Criar de novo (expected = None) quando já existe → conflito.
    assert_eq!(dav.write_if_match(b"x", None).unwrap(), WriteOutcome::Conflict);

    let (bytes, rev_read) = dav.read().unwrap();
    assert_eq!(bytes, b"v1");
    assert_eq!(rev_read.etag, rev1.etag);

    let WriteOutcome::Written(_) = dav.write_if_match(b"v2", Some(&rev1)).unwrap() else { panic!("update") };
    // rev1 ficou velha.
    assert_eq!(dav.write_if_match(b"v3", Some(&rev1)).unwrap(), WriteOutcome::Conflict);
    assert_eq!(server.get_direct("c.kdbx").unwrap(), b"v2");
}

#[test]
fn engine_merges_remote_and_local_edits_over_webdav() {
    let server = Server::start();
    seed(&server, "c.kdbx");
    let (mut mine, mut eng) = SyncEngine::open(server.webdav("c.kdbx"), &creds()).unwrap();

    // Outro dispositivo grava uma entrada nova.
    let (bytes, _) = server.webdav("c.kdbx").read().unwrap();
    let mut other = Vault::open_from_bytes(&bytes, creds().password, None).unwrap();
    other.add_entry(None, entry("Do celular")).unwrap();
    server.put_direct("c.kdbx", other.save_to_bytes(creds().password, None).unwrap());

    mine.add_entry(None, entry("Do desktop")).unwrap();
    let r = eng.sync(&mut mine, &creds(), true).unwrap();
    assert_eq!(r.status, SyncStatus::Pushed);

    let (final_bytes, _) = server.webdav("c.kdbx").read().unwrap();
    let final_vault = Vault::open_from_bytes(&final_bytes, creds().password, None).unwrap();
    let t = titles(&final_vault);
    assert!(t.contains(&"Do celular".to_owned()) && t.contains(&"Do desktop".to_owned()), "{t:?}");
    assert!(!eng.remote_changed().unwrap());
}

#[test]
fn conflict_copies_are_found_merged_and_archived() {
    let server = Server::start();
    seed(&server, "c.kdbx");
    let (mut mine, mut eng) = SyncEngine::open(server.webdav("c.kdbx"), &creds()).unwrap();

    let (bytes, _) = server.webdav("c.kdbx").read().unwrap();
    let mut other = Vault::open_from_bytes(&bytes, creds().password, None).unwrap();
    other.add_entry(None, entry("Offline no tablet")).unwrap();
    // Nome com espaços e parênteses (Nextcloud): precisa passar por percent-encoding.
    server.put_direct(
        "c%20%28conflicted%20copy%202026-01-01%29.kdbx",
        other.save_to_bytes(creds().password, None).unwrap(),
    );

    let r = eng.sync(&mut mine, &creds(), false).unwrap();
    assert_eq!(r.siblings_merged, 1, "{r:?}");
    assert!(titles(&mine).contains(&"Offline no tablet".to_owned()));
    let st = server.state.lock().unwrap();
    assert!(st.files.keys().any(|k| k.ends_with(".kdbx.merged")), "{:?}", st.files.keys().collect::<Vec<_>>());
    assert!(!st.files.keys().any(|k| k.ends_with("%29.kdbx")));
}

#[test]
fn offline_edits_are_cached_and_pushed_when_back() {
    let server = Server::start();
    seed(&server, "c.kdbx");
    let cache_dir = tmp("offline");
    let cache = || OfflineCache::new(&cache_dir, "perfil-1");

    // 1) Abre online: popula o cache.
    let (_, _, src) = SyncEngine::open_cached(server.webdav("c.kdbx"), &creds(), cache()).unwrap();
    assert_eq!(src, OpenSource::Remote);

    // 2) Servidor cai: abre pelo cache e edita.
    server.down.store(true, Ordering::SeqCst);
    let (mut v, mut eng, src) = SyncEngine::open_cached(server.webdav("c.kdbx"), &creds(), cache()).unwrap();
    assert_eq!(src, OpenSource::Cache);
    v.add_entry(None, entry("Criada offline")).unwrap();
    let r = eng.sync(&mut v, &creds(), true).unwrap();
    assert_eq!(r.status, SyncStatus::Offline);
    assert!(eng.has_pending_changes());
    assert!(eng.needs_sync().is_err(), "offline: sem conexão para decidir");

    // 3) O app é reaberto ainda offline: a edição pendente continua no cache.
    let (v2, eng2, src) = SyncEngine::open_cached(server.webdav("c.kdbx"), &creds(), cache()).unwrap();
    assert_eq!(src, OpenSource::Cache);
    assert!(titles(&v2).contains(&"Criada offline".to_owned()));
    assert!(eng2.has_pending_changes());
    drop((v2, eng2));

    // 4) Rede volta e o app reabre online: a edição pendente é mesclada e enviada.
    server.down.store(false, Ordering::SeqCst);
    let (mut v3, mut eng3, src) = SyncEngine::open_cached(server.webdav("c.kdbx"), &creds(), cache()).unwrap();
    assert_eq!(src, OpenSource::Remote);
    assert!(titles(&v3).contains(&"Criada offline".to_owned()));
    assert!(eng3.needs_sync().unwrap());
    assert_eq!(eng3.sync(&mut v3, &creds(), false).unwrap().status, SyncStatus::Pushed);
    assert!(!eng3.has_pending_changes());

    let remote = Vault::open_from_bytes(&server.get_direct("c.kdbx").unwrap(), creds().password, None).unwrap();
    assert!(titles(&remote).contains(&"Criada offline".to_owned()));
    // Cache limpo: reabrir não reaplica nada.
    assert!(!cache().load().unwrap().unwrap().dirty);

    // Sem cache e sem rede: erro claro (não há o que abrir).
    server.down.store(true, Ordering::SeqCst);
    let none = SyncEngine::open_cached(server.webdav("c.kdbx"), &creds(), OfflineCache::new(&cache_dir, "outro"));
    assert!(matches!(none, Err(StorageError::Unavailable(_))));
}
