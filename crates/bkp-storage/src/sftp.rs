//! Backend SFTP (SSH): arquivo `.kdbx` em um servidor acessível por `sftp`.
//!
//! - Autenticação por senha ou chave privada (OpenSSH/PEM/PPK, com senha opcional).
//! - Chave do servidor: *trust on first use* explícito. Sem impressão digital confiada a conexão
//!   falha com [`StorageError::HostKeyUnknown`] (use [`fetch_host_key`] para obtê-la e mostrá-la
//!   ao usuário); se ela mudar, falha com [`StorageError::HostKeyChanged`].
//! - Concorrência otimista por `mtime` (segundos) + tamanho. SFTP não tem escrita condicional, então
//!   há uma janela mínima entre conferir e renomear; o motor de sync repete o ciclo se o arquivo mudar.
//! - Escrita via arquivo temporário + `posix-rename` (atômico) quando o servidor suporta; senão,
//!   renomeia o antigo para o lado, instala o novo e apaga o antigo (restaurando em caso de falha).

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use russh::{
    client,
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, decode_secret_key},
};
use russh_sftp::{
    client::{SftpSession, error::Error as SftpError},
    protocol::{FileAttributes, OpenFlags, StatusCode},
};
use secrecy::{ExposeSecret, SecretString};
use tokio::{io::AsyncWriteExt, runtime::Runtime};

use crate::{
    Result, Revision, SiblingRef, Storage, StorageError, WriteOutcome, local::is_conflict_name,
};

/// Tempo máximo por operação (inclui conexão e autenticação).
const TIMEOUT: Duration = Duration::from_secs(30);

/// Como autenticar no servidor SSH.
#[derive(Clone)]
pub enum SftpAuth {
    /// Usuário e senha.
    Password(SecretString),
    /// Chave privada (texto OpenSSH/PEM/PPK) e, se estiver protegida, a senha dela.
    Key {
        /// Conteúdo da chave privada.
        private_key: SecretString,
        /// Senha da chave.
        passphrase: Option<SecretString>,
    },
}

/// Configuração de acesso ao arquivo `.kdbx` via SFTP.
#[derive(Clone)]
pub struct SftpConfig {
    /// Servidor.
    pub host: String,
    /// Porta (normalmente 22).
    pub port: u16,
    /// Usuário.
    pub username: String,
    /// Credencial.
    pub auth: SftpAuth,
    /// Caminho do arquivo no servidor (relativo ao diretório inicial ou absoluto).
    pub path: String,
    /// Impressão digital confiada do servidor (`SHA256:...`); `None` ainda não confiou.
    pub host_key: Option<String>,
}

struct Conn {
    /// Mantém a sessão SSH viva enquanto o SFTP é usado.
    _handle: client::Handle<Handler>,
    sftp: SftpSession,
}

/// Arquivo `.kdbx` em um servidor SFTP.
pub struct Sftp {
    cfg: SftpConfig,
    parent: String,
    name: String,
    rt: Option<Runtime>,
    conn: Mutex<Option<Conn>>,
}

impl Drop for Sftp {
    fn drop(&mut self) {
        // Derrubar um runtime dentro de contexto assíncrono entra em pânico; isso evita.
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

struct Handler {
    pinned: Option<String>,
    accept_any: bool,
    seen: Arc<Mutex<Option<String>>>,
}

#[allow(clippy::unused_async_trait_impl)]
impl client::Handler for Handler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            return Ok(false);
        };
        let fp = key.fingerprint(HashAlg::Sha256).to_string();
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(fp.clone());
        Ok(self.accept_any || self.pinned.as_deref() == Some(fp.as_str()))
    }
}

fn unavailable(e: impl std::fmt::Display) -> StorageError {
    StorageError::Unavailable(e.to_string())
}

fn is_missing(e: &SftpError) -> bool {
    matches!(e, SftpError::Status(s) if s.status_code == StatusCode::NoSuchFile)
}

fn revision_of(a: &FileAttributes) -> Revision {
    Revision {
        etag: None,
        mtime_ns: a.mtime.map(|s| i64::from(s) * 1_000_000_000),
        size: a.size,
    }
}

/// Cria um runtime próprio: o `Storage` é síncrono e pode ser chamado de qualquer thread.
fn new_runtime() -> Result<Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?)
}

async fn open_ssh(
    host: &str,
    port: u16,
    pinned: Option<String>,
    accept_any: bool,
) -> Result<(client::Handle<Handler>, Arc<Mutex<Option<String>>>)> {
    let seen = Arc::new(Mutex::new(None));
    let handler = Handler {
        pinned: pinned.clone(),
        accept_any,
        seen: Arc::clone(&seen),
    };
    let config = Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(300)),
        ..client::Config::default()
    });
    match client::connect(config, (host, port), handler).await {
        Ok(h) => Ok((h, seen)),
        Err(e) => {
            let found = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
            Err(match (found, pinned) {
                (Some(found), None) => StorageError::HostKeyUnknown { fingerprint: found },
                (Some(found), Some(expected)) if found != expected => {
                    StorageError::HostKeyChanged { expected, found }
                }
                _ => unavailable(e),
            })
        }
    }
}

/// Conecta sem confiar em nada e devolve a impressão digital (`SHA256:...`) apresentada pelo
/// servidor, para o usuário conferir e então guardá-la em [`SftpConfig::host_key`].
pub fn fetch_host_key(host: &str, port: u16) -> Result<String> {
    let rt = new_runtime()?;
    let out = rt.block_on(async {
        let (handle, seen) = tokio::time::timeout(TIMEOUT, open_ssh(host, port, None, true))
            .await
            .map_err(|_| unavailable("tempo esgotado"))??;
        let _ = handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
        let fp = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        fp.ok_or_else(|| unavailable("o servidor não apresentou uma chave"))
    });
    rt.shutdown_background();
    out
}

async fn connect(cfg: &SftpConfig) -> Result<Conn> {
    if cfg.host_key.is_none() {
        // Falha com a impressão digital para o usuário confiar antes de enviar qualquer credencial.
        open_ssh(&cfg.host, cfg.port, None, false).await?;
        return Err(unavailable("chave do servidor não confiada"));
    }
    let (mut handle, _) = open_ssh(&cfg.host, cfg.port, cfg.host_key.clone(), false).await?;

    let result = match &cfg.auth {
        SftpAuth::Password(pw) => handle
            .authenticate_password(cfg.username.clone(), pw.expose_secret())
            .await
            .map_err(unavailable)?,
        SftpAuth::Key {
            private_key,
            passphrase,
        } => {
            let key = decode_secret_key(
                private_key.expose_secret(),
                passphrase.as_ref().map(ExposeSecret::expose_secret),
            )
            .map_err(|e| StorageError::InvalidConfig(format!("chave privada inválida: {e}")))?;
            let hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(unavailable)?
                .flatten();
            handle
                .authenticate_publickey(
                    cfg.username.clone(),
                    PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                )
                .await
                .map_err(unavailable)?
        }
    };
    if !result.success() {
        return Err(StorageError::Unauthorized);
    }

    let channel = handle.channel_open_session().await.map_err(unavailable)?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(unavailable)?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(unavailable)?;
    Ok(Conn {
        _handle: handle,
        sftp,
    })
}

async fn stat(sftp: &SftpSession, path: &str) -> Result<Option<Revision>> {
    match sftp.metadata(path).await {
        Ok(a) => Ok(Some(revision_of(&a))),
        Err(e) if is_missing(&e) => Ok(None),
        Err(e) => Err(unavailable(e)),
    }
}

/// Renomeia substituindo o destino, com `posix-rename` se existir.
async fn replace(sftp: &SftpSession, from: &str, to: &str) -> Result<()> {
    if sftp.posix_rename(from, to).await.map_err(unavailable)? {
        return Ok(());
    }
    let old = format!("{to}.bkp-old");
    let had_old = match sftp.rename(to, &old).await {
        Ok(()) => true,
        Err(e) if is_missing(&e) => false,
        Err(e) => return Err(unavailable(e)),
    };
    if let Err(e) = sftp.rename(from, to).await {
        if had_old {
            let _ = sftp.rename(&old, to).await;
        }
        return Err(unavailable(e));
    }
    if had_old {
        let _ = sftp.remove_file(old).await;
    }
    Ok(())
}

impl Sftp {
    /// Valida a configuração e prepara o cliente. A conexão é aberta sob demanda.
    pub fn new(cfg: SftpConfig) -> Result<Self> {
        if cfg.host.trim().is_empty() || cfg.username.is_empty() || cfg.path.is_empty() {
            return Err(StorageError::InvalidConfig(
                "servidor, usuário e caminho do arquivo são obrigatórios".into(),
            ));
        }
        if cfg.path.ends_with('/') {
            return Err(StorageError::InvalidConfig(
                "o caminho deve apontar para um arquivo".into(),
            ));
        }
        let (parent, name) = match cfg.path.rsplit_once('/') {
            Some(("", name)) => ("/".to_string(), name.to_string()),
            Some((parent, name)) => (parent.to_string(), name.to_string()),
            None => (".".to_string(), cfg.path.clone()),
        };
        Ok(Self {
            cfg,
            parent,
            name,
            rt: Some(new_runtime()?),
            conn: Mutex::new(None),
        })
    }

    /// Testa conexão, autenticação e se a pasta do arquivo existe.
    pub fn test_connection(&self) -> Result<()> {
        let parent = self.parent.clone();
        self.run(async |sftp| match sftp.metadata(&parent).await {
            Ok(_) => Ok(()),
            Err(e) if is_missing(&e) => Err(StorageError::InvalidConfig(format!(
                "a pasta {parent} não existe no servidor"
            ))),
            Err(e) => Err(unavailable(e)),
        })
    }

    #[allow(clippy::needless_pass_by_value)]
    /// Executa uma operação, reconectando uma vez se a conexão em cache tiver caído.
    fn run<T>(&self, op: impl AsyncFn(&SftpSession) -> Result<T>) -> Result<T> {
        let Some(rt) = &self.rt else {
            return Err(unavailable("cliente encerrado"));
        };
        let mut guard = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        for attempt in 0..2 {
            let fresh = guard.is_none();
            let outcome = rt.block_on(async {
                tokio::time::timeout(TIMEOUT, async {
                    if guard.is_none() {
                        *guard = Some(connect(&self.cfg).await?);
                    }
                    let conn = guard.as_ref().ok_or_else(|| unavailable("sem conexão"))?;
                    op(&conn.sftp).await
                })
                .await
                .unwrap_or_else(|_| Err(unavailable("tempo esgotado")))
            });
            match outcome {
                Err(e) if e.is_unavailable() => {
                    *guard = None;
                    if fresh || attempt == 1 {
                        return Err(e);
                    }
                }
                other => return other,
            }
        }
        Err(unavailable("falha ao reconectar"))
    }

    fn join(&self, name: &str) -> String {
        if self.parent == "/" {
            format!("/{name}")
        } else {
            format!("{}/{name}", self.parent)
        }
    }
}

impl Storage for Sftp {
    fn revision(&self) -> Result<Option<Revision>> {
        self.run(async |sftp| stat(sftp, &self.cfg.path).await)
    }

    fn read(&self) -> Result<(Vec<u8>, Revision)> {
        self.run(async |sftp| {
            // Revisão lida ANTES do conteúdo (mesma garantia do `LocalFile`).
            let rev = stat(sftp, &self.cfg.path).await?.ok_or_else(|| {
                StorageError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "arquivo do cofre não existe no servidor",
                ))
            })?;
            let bytes = sftp.read(&self.cfg.path).await.map_err(unavailable)?;
            Ok((bytes, rev))
        })
    }

    fn write_if_match(&self, bytes: &[u8], expected: Option<&Revision>) -> Result<WriteOutcome> {
        let nonce = getrandom::u64()?;
        let tmp = self.join(&format!(".bkp-tmp-{nonce:016x}"));
        self.run(async |sftp| {
            if stat(sftp, &self.cfg.path).await?.as_ref() != expected {
                return Ok(WriteOutcome::Conflict);
            }
            let mut attrs = FileAttributes::empty();
            attrs.permissions = Some(0o600);
            let written = async {
                let mut file = sftp
                    .open_with_flags_and_attributes(
                        &tmp,
                        OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                        attrs,
                    )
                    .await
                    .map_err(unavailable)?;
                file.write_all(bytes).await.map_err(unavailable)?;
                file.shutdown().await.map_err(unavailable)?;
                // Reconfere logo antes de instalar para estreitar a janela de corrida.
                if stat(sftp, &self.cfg.path).await?.as_ref() != expected {
                    return Ok(false);
                }
                replace(sftp, &tmp, &self.cfg.path).await?;
                Ok(true)
            }
            .await;
            match written {
                Ok(true) => {
                    let rev = stat(sftp, &self.cfg.path).await?.unwrap_or_default();
                    Ok(WriteOutcome::Written(rev))
                }
                Ok(false) => {
                    let _ = sftp.remove_file(&tmp).await;
                    Ok(WriteOutcome::Conflict)
                }
                Err(e) => {
                    let _ = sftp.remove_file(&tmp).await;
                    Err(e)
                }
            }
        })
    }

    fn list_conflict_siblings(&self) -> Result<Vec<SiblingRef>> {
        let (stem, ext) = match self.name.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s.to_string(), e.to_string()),
            _ => (self.name.clone(), String::new()),
        };
        self.run(async |sftp| {
            let dir = sftp.read_dir(&self.parent).await.map_err(unavailable)?;
            let mut out: Vec<SiblingRef> = dir
                .map(|entry| entry.file_name())
                .filter(|n| is_conflict_name(n, &stem, &ext))
                .map(|n| SiblingRef {
                    id: self.join(&n),
                    name: n,
                })
                .collect();
            out.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(out)
        })
    }

    fn read_sibling(&self, sibling: &SiblingRef) -> Result<Vec<u8>> {
        self.run(async |sftp| sftp.read(&sibling.id).await.map_err(unavailable))
    }

    fn archive_sibling(&self, sibling: &SiblingRef) -> Result<()> {
        let to = format!("{}.merged", sibling.id);
        self.run(async |sftp| replace(sftp, &sibling.id, &to).await)
    }
}
