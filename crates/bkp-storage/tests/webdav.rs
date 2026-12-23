//! WebDAV contra um servidor mínimo em memória (ETag, If-Match, PROPFIND, MOVE, auth, "rede caída").

use std::sync::atomic::Ordering;

use bkp_core::{NewEntry, Vault};
use bkp_storage::{
    Credentials, OfflineCache, OpenSource, Storage, StorageError, SyncEngine, SyncStatus, WebDav,
    WebDavConfig, WriteOutcome,
    testing::{MockWebDav as Server, USER},
};
use secrecy::SecretString;

fn creds() -> Credentials {
    Credentials {
        password: Some(SecretString::from("mestre".to_owned())),
        keyfile: None,
    }
}

fn entry(title: &str) -> NewEntry {
    NewEntry {
        title: title.to_owned(),
        ..NewEntry::default()
    }
}

fn seed(server: &Server, name: &str) -> Vec<u8> {
    let mut v = Vault::create(Some("Nuvem"));
    v.add_entry(None, entry("Base")).unwrap();
    let bytes = v.save_to_bytes(creds().password, None).unwrap();
    server.put_direct(name, bytes.clone());
    bytes
}

fn titles(v: &Vault) -> Vec<String> {
    v.list(None, true)
        .unwrap()
        .into_iter()
        .map(|e| e.title)
        .collect()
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
    assert!(matches!(
        bad("http://nuvem.exemplo.com/dav/c.kdbx", false),
        Some(StorageError::InvalidConfig(_))
    ));
    assert!(bad("http://nuvem.exemplo.com/dav/c.kdbx", true).is_none());
    assert!(matches!(
        bad("https://nuvem.exemplo.com/dav/", false),
        Some(StorageError::InvalidConfig(_))
    ));
    assert!(matches!(
        bad("ftp://x/c.kdbx", false),
        Some(StorageError::InvalidConfig(_))
    ));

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

    let WriteOutcome::Written(rev1) = dav.write_if_match(b"v1", None).unwrap() else {
        panic!("criação")
    };
    // Criar de novo (expected = None) quando já existe → conflito.
    assert_eq!(
        dav.write_if_match(b"x", None).unwrap(),
        WriteOutcome::Conflict
    );

    let (bytes, rev_read) = dav.read().unwrap();
    assert_eq!(bytes, b"v1");
    assert_eq!(rev_read.etag, rev1.etag);

    let WriteOutcome::Written(_) = dav.write_if_match(b"v2", Some(&rev1)).unwrap() else {
        panic!("update")
    };
    // rev1 ficou velha.
    assert_eq!(
        dav.write_if_match(b"v3", Some(&rev1)).unwrap(),
        WriteOutcome::Conflict
    );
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
    server.put_direct(
        "c.kdbx",
        other.save_to_bytes(creds().password, None).unwrap(),
    );

    mine.add_entry(None, entry("Do desktop")).unwrap();
    let r = eng.sync(&mut mine, &creds(), true).unwrap();
    assert_eq!(r.status, SyncStatus::Pushed);

    let (final_bytes, _) = server.webdav("c.kdbx").read().unwrap();
    let final_vault = Vault::open_from_bytes(&final_bytes, creds().password, None).unwrap();
    let t = titles(&final_vault);
    assert!(
        t.contains(&"Do celular".to_owned()) && t.contains(&"Do desktop".to_owned()),
        "{t:?}"
    );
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
    assert!(
        st.files.keys().any(|k| k.ends_with(".kdbx.merged")),
        "{:?}",
        st.files.keys().collect::<Vec<_>>()
    );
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
    let (mut v, mut eng, src) =
        SyncEngine::open_cached(server.webdav("c.kdbx"), &creds(), cache()).unwrap();
    assert_eq!(src, OpenSource::Cache);
    v.add_entry(None, entry("Criada offline")).unwrap();
    let r = eng.sync(&mut v, &creds(), true).unwrap();
    assert_eq!(r.status, SyncStatus::Offline);
    assert!(eng.has_pending_changes());
    assert!(
        eng.needs_sync().is_err(),
        "offline: sem conexão para decidir"
    );

    // 3) O app é reaberto ainda offline: a edição pendente continua no cache.
    let (v2, eng2, src) =
        SyncEngine::open_cached(server.webdav("c.kdbx"), &creds(), cache()).unwrap();
    assert_eq!(src, OpenSource::Cache);
    assert!(titles(&v2).contains(&"Criada offline".to_owned()));
    assert!(eng2.has_pending_changes());
    drop((v2, eng2));

    // 4) Rede volta e o app reabre online: a edição pendente é mesclada e enviada.
    server.down.store(false, Ordering::SeqCst);
    let (mut v3, mut eng3, src) =
        SyncEngine::open_cached(server.webdav("c.kdbx"), &creds(), cache()).unwrap();
    assert_eq!(src, OpenSource::Remote);
    assert!(titles(&v3).contains(&"Criada offline".to_owned()));
    assert!(eng3.needs_sync().unwrap());
    assert_eq!(
        eng3.sync(&mut v3, &creds(), false).unwrap().status,
        SyncStatus::Pushed
    );
    assert!(!eng3.has_pending_changes());

    let remote = Vault::open_from_bytes(
        &server.get_direct("c.kdbx").unwrap(),
        creds().password,
        None,
    )
    .unwrap();
    assert!(titles(&remote).contains(&"Criada offline".to_owned()));
    // Cache limpo: reabrir não reaplica nada.
    assert!(!cache().load().unwrap().unwrap().dirty);

    // Sem cache e sem rede: erro claro (não há o que abrir).
    server.down.store(true, Ordering::SeqCst);
    let none = SyncEngine::open_cached(
        server.webdav("c.kdbx"),
        &creds(),
        OfflineCache::new(&cache_dir, "outro"),
    );
    assert!(matches!(none, Err(StorageError::Unavailable(_))));
}
