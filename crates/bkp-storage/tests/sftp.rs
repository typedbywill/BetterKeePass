//! SFTP contra um servidor SSH/SFTP mínimo em memória do processo (pasta temporária como raiz).
//!
//! As chaves abaixo são descartáveis, geradas só para estes testes.

use std::{
    collections::{HashMap, HashSet},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

use bkp_core::{NewEntry, Vault};
use bkp_storage::{
    Credentials, OfflineCache, OpenSource, Sftp, SftpAuth, SftpConfig, Storage, StorageError,
    SyncEngine, SyncStatus, WriteOutcome, fetch_host_key,
};
use russh::{
    Channel, ChannelId,
    keys::{PublicKey, decode_secret_key},
    server::{Auth, ChannelOpenHandle, Msg, Session, VerifiedPublicKey},
};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status,
    StatusCode, Version,
};
use secrecy::SecretString;
use tokio::net::TcpListener;

const HOST_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACCj/96+tRfA44rJN+zSGZgdIbd54oAkO9koYf5tdkmKzAAAAIgQuJcRELiX
EQAAAAtzc2gtZWQyNTUxOQAAACCj/96+tRfA44rJN+zSGZgdIbd54oAkO9koYf5tdkmKzA
AAAED1o15C7zwSZWmayzRQ42XUeERlmArCMOt3/grninTeXKP/3r61F8Djisk37NIZmB0h
t3nigCQ72Shh/m12SYrMAAAABHRlc3QB
-----END OPENSSH PRIVATE KEY-----";
const USER_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACDkk8ZAUPQu/wg3oeTPlBncHZG5qKSPBhJU7VH9kAjAlgAAAIhjK/56Yyv+
egAAAAtzc2gtZWQyNTUxOQAAACDkk8ZAUPQu/wg3oeTPlBncHZG5qKSPBhJU7VH9kAjAlg
AAAEDUWl5m6qpLKMbuptiPUNLSXwncNOTVgeft0o0nZSZZM+STxkBQ9C7/CDeh5M+UGdwd
kbmopI8GElTtUf2QCMCWAAAABHRlc3QB
-----END OPENSSH PRIVATE KEY-----";
const PASSWORD: &str = "segredo-ssh";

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

fn titles(v: &Vault) -> Vec<String> {
    v.list(None, true)
        .unwrap()
        .into_iter()
        .map(|e| e.title)
        .collect()
}

// ---------------------------------------------------------------- servidor de teste

struct Server {
    port: u16,
    root: PathBuf,
    down: Arc<AtomicBool>,
    fingerprint: String,
    _rt: tokio::runtime::Runtime,
}

impl Server {
    fn start(name: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "bkp-sftp-{name}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let down = Arc::new(AtomicBool::new(false));
        let listener = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = Arc::new(russh::server::Config {
            auth_rejection_time: Duration::from_millis(1),
            auth_rejection_time_initial: Some(Duration::from_millis(0)),
            keys: vec![decode_secret_key(HOST_KEY, None).unwrap()],
            ..Default::default()
        });
        let user_pub = decode_secret_key(USER_KEY, None)
            .unwrap()
            .public_key()
            .clone();
        let (root2, down2) = (root.clone(), Arc::clone(&down));
        rt.spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    return;
                };
                if down2.load(Ordering::SeqCst) {
                    continue; // fecha a conexão
                }
                let h = Ssh {
                    root: root2.clone(),
                    down: Arc::clone(&down2),
                    user_pub: user_pub.clone(),
                    channels: HashMap::new(),
                };
                let cfg = Arc::clone(&config);
                tokio::spawn(async move {
                    if let Ok(s) = russh::server::run_stream(cfg, sock, h).await {
                        let _ = s.await;
                    }
                });
            }
        });
        let fingerprint = fetch_host_key("127.0.0.1", port).unwrap();
        Self {
            port,
            root,
            down,
            fingerprint,
            _rt: rt,
        }
    }

    fn fingerprint(&self) -> String {
        self.fingerprint.clone()
    }

    fn cfg(&self, path: &str) -> SftpConfig {
        SftpConfig {
            host: "127.0.0.1".into(),
            port: self.port,
            username: "ana".into(),
            auth: SftpAuth::Password(SecretString::from(PASSWORD.to_owned())),
            path: path.into(),
            host_key: Some(self.fingerprint()),
        }
    }

    fn sftp(&self, path: &str) -> Sftp {
        Sftp::new(self.cfg(path)).unwrap()
    }

    fn file(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

struct Ssh {
    root: PathBuf,
    down: Arc<AtomicBool>,
    user_pub: PublicKey,
    channels: HashMap<ChannelId, Channel<Msg>>,
}

#[allow(clippy::unused_async_trait_impl)]
impl russh::server::Handler for Ssh {
    type Error = anyhow_free::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == "ana" && password == PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(
            if user == "ana" && key.public_key.key_data() == self.user_pub.key_data() {
                Auth::Accept
            } else {
                Auth::reject()
            },
        )
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if name == "sftp"
            && let Some(ch) = self.channels.remove(&id)
        {
            session.channel_success(id)?;
            let fs = Fs {
                root: self.root.clone(),
                down: Arc::clone(&self.down),
                ..Fs::default()
            };
            russh_sftp::server::run(ch.into_stream(), fs).await;
        } else {
            session.channel_failure(id)?;
        }
        Ok(())
    }
}

///  basta como tipo de erro do handler do servidor.
mod anyhow_free {
    pub use russh::Error;
}

#[derive(Default)]
struct Fs {
    root: PathBuf,
    down: Arc<AtomicBool>,
    next: u32,
    files: HashMap<String, std::fs::File>,
    dirs: HashMap<String, PathBuf>,
    listed: HashSet<String>,
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".into(),
        language_tag: "en".into(),
    }
}

fn io_status(e: &std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

fn attrs_of(m: &std::fs::Metadata) -> FileAttributes {
    let mtime = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| u32::try_from(d.as_secs()).ok());
    FileAttributes {
        size: Some(m.len()),
        mtime,
        ..FileAttributes::default()
    }
}

impl Fs {
    fn path(&self, p: &str) -> PathBuf {
        self.root.join(p.trim_start_matches('/'))
    }

    fn alive(&self) -> Result<(), StatusCode> {
        if self.down.load(Ordering::SeqCst) {
            Err(StatusCode::ConnectionLost)
        } else {
            Ok(())
        }
    }

    fn new_handle(&mut self) -> String {
        self.next += 1;
        format!("h{}", self.next)
    }
}

#[allow(clippy::unused_async_trait_impl)]
impl russh_sftp::server::Handler for Fs {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(&mut self, _v: u32, _e: HashMap<String, String>) -> Result<Version, Self::Error> {
        Ok(Version::new()) // sem : exercita o caminho de contingência
    }

    async fn open(
        &mut self,
        id: u32,
        filename: SftpString,
        flags: OpenFlags,
        _a: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        self.alive()?;
        let mut o = std::fs::OpenOptions::new();
        o.read(flags.contains(OpenFlags::READ))
            .write(flags.contains(OpenFlags::WRITE));
        if flags.contains(OpenFlags::CREATE) {
            if flags.contains(OpenFlags::EXCLUDE) {
                o.create_new(true);
            } else {
                o.create(true);
            }
        }
        if flags.contains(OpenFlags::TRUNCATE) {
            o.truncate(true);
        }
        let f = o.open(self.path(&filename)).map_err(|e| io_status(&e))?;
        let h = self.new_handle();
        self.files.insert(h.clone(), f);
        Ok(Handle {
            id,
            handle: SftpHandle::from(h),
        })
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        let h = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        self.files.remove(&h);
        self.dirs.remove(&h);
        Ok(ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        self.alive()?;
        let h = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let f = self.files.get(&h).ok_or(StatusCode::Failure)?;
        let mut buf = vec![0u8; len as usize];
        let n = f.read_at(&mut buf, offset).map_err(|e| io_status(&e))?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        buf.truncate(n);
        Ok(Data { id, data: buf })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        self.alive()?;
        let h = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let f = self.files.get(&h).ok_or(StatusCode::Failure)?;
        f.write_all_at(&data, offset).map_err(|e| io_status(&e))?;
        Ok(ok(id))
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        self.alive()?;
        let m = std::fs::metadata(self.path(&path)).map_err(|e| io_status(&e))?;
        Ok(Attrs {
            id,
            attrs: attrs_of(&m),
        })
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        self.stat(id, path).await
    }

    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, Self::Error> {
        let h = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let m = self
            .files
            .get(&h)
            .ok_or(StatusCode::Failure)?
            .metadata()
            .map_err(|e| io_status(&e))?;
        Ok(Attrs {
            id,
            attrs: attrs_of(&m),
        })
    }

    async fn setstat(
        &mut self,
        id: u32,
        _p: SftpString,
        _a: FileAttributes,
    ) -> Result<Status, Self::Error> {
        Ok(ok(id))
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        _h: SftpHandle,
        _a: FileAttributes,
    ) -> Result<Status, Self::Error> {
        Ok(ok(id))
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, Self::Error> {
        self.alive()?;
        let p = self.path(&path);
        if !p.is_dir() {
            return Err(StatusCode::NoSuchFile);
        }
        let h = self.new_handle();
        self.dirs.insert(h.clone(), p);
        Ok(Handle {
            id,
            handle: SftpHandle::from(h),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        let h = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        if !self.listed.insert(h.clone()) {
            return Err(StatusCode::Eof);
        }
        let dir = self.dirs.get(&h).ok_or(StatusCode::Failure)?;
        let files = std::fs::read_dir(dir)
            .map_err(|e| io_status(&e))?
            .filter_map(Result::ok)
            .map(|e| {
                File::new(
                    e.file_name().to_string_lossy().into_owned(),
                    e.metadata().map(|m| attrs_of(&m)).unwrap_or_default(),
                )
            })
            .collect();
        Ok(Name { id, files })
    }

    async fn remove(&mut self, id: u32, filename: SftpString) -> Result<Status, Self::Error> {
        self.alive()?;
        std::fs::remove_file(self.path(&filename)).map_err(|e| io_status(&e))?;
        Ok(ok(id))
    }

    async fn rename(
        &mut self,
        id: u32,
        old: SftpString,
        new: SftpString,
    ) -> Result<Status, Self::Error> {
        self.alive()?;
        let to = self.path(&new);
        if to.exists() {
            return Err(StatusCode::Failure); // SFTP v3: não sobrescreve
        }
        std::fs::rename(self.path(&old), to).map_err(|e| io_status(&e))?;
        Ok(ok(id))
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, Self::Error> {
        Ok(Name {
            id,
            files: vec![File::dummy(path)],
        })
    }
}

// ---------------------------------------------------------------- testes

fn seed(server: &Server, rel: &str) {
    let mut v = Vault::create(Some("SFTP"));
    v.add_entry(None, entry("Base")).unwrap();
    let bytes = v.save_to_bytes(creds().password, None).unwrap();
    let p = server.file(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

fn tmpdir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bkp-sftp-cache-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn leftovers(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("bkp-tmp") || n.ends_with(".bkp-old"))
        .collect();
    v.sort();
    v
}

#[test]
fn host_key_is_trusted_explicitly() {
    let server = Server::start("hostkey");
    let fp = server.fingerprint();
    assert!(fp.starts_with("SHA256:"));

    let mut cfg = server.cfg("c.kdbx");
    cfg.host_key = None;
    let s = Sftp::new(cfg.clone()).unwrap();
    assert!(
        matches!(s.revision(), Err(StorageError::HostKeyUnknown { fingerprint }) if fingerprint == fp)
    );

    cfg.host_key = Some("SHA256:outra".into());
    let s = Sftp::new(cfg.clone()).unwrap();
    assert!(matches!(s.revision(), Err(StorageError::HostKeyChanged { found, .. }) if found == fp));

    cfg.host_key = Some(fp);
    assert_eq!(Sftp::new(cfg).unwrap().revision().unwrap(), None);
}

#[test]
fn auth_by_password_and_key() {
    let server = Server::start("auth");

    let mut cfg = server.cfg("c.kdbx");
    cfg.auth = SftpAuth::Password(SecretString::from("errada".to_owned()));
    assert!(matches!(
        Sftp::new(cfg.clone()).unwrap().revision(),
        Err(StorageError::Unauthorized)
    ));

    cfg.auth = SftpAuth::Key {
        private_key: SecretString::from(USER_KEY.to_owned()),
        passphrase: None,
    };
    assert_eq!(Sftp::new(cfg.clone()).unwrap().revision().unwrap(), None);

    cfg.auth = SftpAuth::Key {
        private_key: SecretString::from(HOST_KEY.to_owned()),
        passphrase: None,
    };
    assert!(matches!(
        Sftp::new(cfg.clone()).unwrap().revision(),
        Err(StorageError::Unauthorized)
    ));

    cfg.auth = SftpAuth::Key {
        private_key: SecretString::from("lixo".to_owned()),
        passphrase: None,
    };
    assert!(matches!(
        Sftp::new(cfg).unwrap().revision(),
        Err(StorageError::InvalidConfig(_))
    ));

    assert!(
        Sftp::new(SftpConfig {
            path: "pasta/".into(),
            ..server.cfg("x")
        })
        .is_err()
    );
}

#[test]
fn storage_roundtrip_conflict_and_siblings() {
    let server = Server::start("storage");
    std::fs::create_dir_all(server.file("vaults")).unwrap();
    let s = server.sftp("vaults/c.kdbx");
    s.test_connection().unwrap();
    assert!(server.sftp("nao/existe.kdbx").test_connection().is_err());

    assert_eq!(s.revision().unwrap(), None);
    // Não existe: só grava se o chamador espera isso.
    let WriteOutcome::Written(r1) = s.write_if_match(b"um", None).unwrap() else {
        panic!()
    };
    assert_eq!(
        s.write_if_match(b"x", None).unwrap(),
        WriteOutcome::Conflict
    );
    let (bytes, rev) = s.read().unwrap();
    assert_eq!((bytes.as_slice(), &rev), (b"um".as_slice(), &r1));

    // Atualiza com a revisão certa (sem : usa o caminho de contingência).
    let WriteOutcome::Written(r2) = s.write_if_match(b"dois!", Some(&r1)).unwrap() else {
        panic!()
    };
    assert_eq!(
        std::fs::read(server.file("vaults/c.kdbx")).unwrap(),
        b"dois!"
    );
    // Revisão velha: conflito e nada muda.
    assert_eq!(
        s.write_if_match(b"nope", Some(&r1)).unwrap(),
        WriteOutcome::Conflict
    );
    assert_eq!(s.read().unwrap().1, r2);
    assert!(
        leftovers(&server.file("vaults")).is_empty(),
        "sem temporários: {:?}",
        leftovers(&server.file("vaults"))
    );

    // Cópias conflitantes.
    std::fs::write(
        server.file("vaults/c.sync-conflict-20260101-000000-ABCDEFG.kdbx"),
        b"irmao",
    )
    .unwrap();
    std::fs::write(server.file("vaults/outro.kdbx"), b"nao").unwrap();
    let sib = s.list_conflict_siblings().unwrap();
    assert_eq!(sib.len(), 1);
    assert_eq!(s.read_sibling(&sib[0]).unwrap(), b"irmao");
    s.archive_sibling(&sib[0]).unwrap();
    assert_eq!(s.list_conflict_siblings().unwrap().len(), 0);
    assert!(
        server
            .file("vaults/c.sync-conflict-20260101-000000-ABCDEFG.kdbx.merged")
            .exists()
    );
}

#[test]
fn two_devices_merge_through_sftp() {
    let server = Server::start("merge");
    seed(&server, "docs/c.kdbx");

    let (mut a, mut ea) = SyncEngine::open(server.sftp("docs/c.kdbx"), &creds()).unwrap();
    let (mut b, mut eb) = SyncEngine::open(server.sftp("docs/c.kdbx"), &creds()).unwrap();

    a.add_entry(None, entry("Do A")).unwrap();
    assert_eq!(
        ea.sync(&mut a, &creds(), true).unwrap().status,
        SyncStatus::Pushed
    );

    // B também editou sem ver a mudança de A.
    std::thread::sleep(Duration::from_millis(1100));
    b.add_entry(None, entry("Do B")).unwrap();
    let r = eb.sync(&mut b, &creds(), true).unwrap();
    assert_eq!(r.status, SyncStatus::Pushed);
    assert_eq!(r.merge.added, 1);
    assert!(titles(&b).contains(&"Do A".to_owned()));

    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(
        ea.sync(&mut a, &creds(), false).unwrap().status,
        SyncStatus::Pulled
    );
    let mut ta = titles(&a);
    ta.sort();
    assert_eq!(ta, ["Base", "Do A", "Do B"]);
    assert_eq!(leftovers(&server.file("docs")).len(), 0);
}

#[test]
fn engine_absorbs_syncthing_copy() {
    let server = Server::start("sib");
    seed(&server, "c.kdbx");
    let mut other = Vault::open(&server.file("c.kdbx"), creds().password, None).unwrap();
    other.add_entry(None, entry("Veio do celular")).unwrap();
    other
        .save(
            &server.file("c.sync-conflict-20260101-000000-ABC.kdbx"),
            creds().password,
            None,
        )
        .unwrap();

    let (mut v, mut eng) = SyncEngine::open(server.sftp("c.kdbx"), &creds()).unwrap();
    let r = eng.sync(&mut v, &creds(), false).unwrap();
    assert_eq!(r.siblings_merged, 1);
    assert!(titles(&v).contains(&"Veio do celular".to_owned()));
    assert!(
        !server
            .file("c.sync-conflict-20260101-000000-ABC.kdbx")
            .exists()
    );
    let on_server = Vault::open(&server.file("c.kdbx"), creds().password, None).unwrap();
    assert!(titles(&on_server).contains(&"Veio do celular".to_owned()));
}

#[test]
fn offline_cache_and_reconnect() {
    let server = Server::start("offline");
    seed(&server, "c.kdbx");
    let dir = tmpdir("offline");
    let cache = || OfflineCache::new(&dir, "sftp-1");

    let (mut v, mut eng, src) =
        SyncEngine::open_cached(server.sftp("c.kdbx"), &creds(), cache()).unwrap();
    assert_eq!(src, OpenSource::Remote);

    // A conexão já estabelecida cai e o servidor não aceita novas.
    server.down.store(true, Ordering::SeqCst);
    v.add_entry(None, entry("Offline")).unwrap();
    assert_eq!(
        eng.sync(&mut v, &creds(), true).unwrap().status,
        SyncStatus::Offline
    );
    assert!(eng.has_pending_changes());

    let (v2, _, src) = SyncEngine::open_cached(server.sftp("c.kdbx"), &creds(), cache()).unwrap();
    assert_eq!(src, OpenSource::Cache);
    assert!(titles(&v2).contains(&"Offline".to_owned()));

    server.down.store(false, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(
        eng.sync(&mut v, &creds(), false).unwrap().status,
        SyncStatus::Pushed
    );
    let on_server = Vault::open(&server.file("c.kdbx"), creds().password, None).unwrap();
    assert!(titles(&on_server).contains(&"Offline".to_owned()));
}
