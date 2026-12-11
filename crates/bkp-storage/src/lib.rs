//! Armazenamento e sincronização de cofres `.kdbx`.
//!
//! - [`Storage`]: onde o arquivo vive (pasta local sincronizada por Syncthing, WebDAV, SFTP…).
//! - [`SyncEngine`]: ciclo "ler remoto → mesclar → gravar se ninguém mexeu no meio".

mod cache;
mod engine;
mod error;
mod local;
#[cfg(feature = "sftp")]
mod sftp;
/// Servidor WebDAV simulado para testes.
#[cfg(feature = "testing")]
pub mod testing;
#[cfg(feature = "webdav")]
mod webdav;

pub use cache::{CachedVault, OfflineCache};
pub use engine::{
    Credentials, DeviceIdentity, OpenSource, SyncEngine, SyncReport, SyncState, SyncStatus,
};
pub use error::{Result, StorageError};
pub use local::LocalFile;
#[cfg(feature = "sftp")]
pub use sftp::{Sftp, SftpAuth, SftpConfig, fetch_host_key};
#[cfg(feature = "webdav")]
pub use webdav::{WebDav, WebDavConfig};

use serde::{Deserialize, Serialize};

/// Identifica uma versão do arquivo remoto, usada para detectar alterações concorrentes.
///
/// Dois valores iguais significam "mesmo conteúdo"; para backends sem ETag usa-se `mtime` + `size`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Revision {
    /// ETag do servidor, quando existir.
    pub etag: Option<String>,
    /// Data de modificação em nanossegundos desde a época Unix.
    pub mtime_ns: Option<i64>,
    /// Tamanho em bytes.
    pub size: Option<u64>,
}

/// Resultado de uma escrita condicional.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteOutcome {
    /// Gravado; contém a nova revisão.
    Written(Revision),
    /// O arquivo mudou desde `expected`; nada foi gravado.
    Conflict,
}

/// Cópia conflitante criada por Syncthing/Nextcloud/Dropbox ao lado do arquivo principal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiblingRef {
    /// Identificador interno (caminho/URL) usado por [`Storage::read_sibling`].
    pub id: String,
    /// Nome para exibição.
    pub name: String,
}

/// Local onde o arquivo `.kdbx` é armazenado.
pub trait Storage: Send + Sync {
    /// Revisão atual, ou `None` se o arquivo ainda não existe. Deve ser barata (stat/HEAD).
    fn revision(&self) -> Result<Option<Revision>>;

    /// Lê o conteúdo e a revisão correspondente.
    fn read(&self) -> Result<(Vec<u8>, Revision)>;

    /// Grava `bytes` apenas se a revisão atual ainda for `expected` (`None` = o arquivo não deve existir).
    fn write_if_match(&self, bytes: &[u8], expected: Option<&Revision>) -> Result<WriteOutcome>;

    /// Lista cópias conflitantes (`*.sync-conflict-*`, "(conflicted copy)" etc.).
    fn list_conflict_siblings(&self) -> Result<Vec<SiblingRef>>;

    /// Lê o conteúdo de uma cópia conflitante.
    fn read_sibling(&self, sibling: &SiblingRef) -> Result<Vec<u8>>;

    /// Marca a cópia como já mesclada (renomeia para `.merged`) para não ser processada de novo.
    fn archive_sibling(&self, sibling: &SiblingRef) -> Result<()>;
}

impl<T: Storage + ?Sized> Storage for Box<T> {
    fn revision(&self) -> Result<Option<Revision>> {
        (**self).revision()
    }
    fn read(&self) -> Result<(Vec<u8>, Revision)> {
        (**self).read()
    }
    fn write_if_match(&self, bytes: &[u8], expected: Option<&Revision>) -> Result<WriteOutcome> {
        (**self).write_if_match(bytes, expected)
    }
    fn list_conflict_siblings(&self) -> Result<Vec<SiblingRef>> {
        (**self).list_conflict_siblings()
    }
    fn read_sibling(&self, sibling: &SiblingRef) -> Result<Vec<u8>> {
        (**self).read_sibling(sibling)
    }
    fn archive_sibling(&self, sibling: &SiblingRef) -> Result<()> {
        (**self).archive_sibling(sibling)
    }
}
