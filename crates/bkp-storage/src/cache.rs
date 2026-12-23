//! Cópia local (já criptografada pela chave do cofre) de um cofre remoto, para abrir offline.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{Result, Revision};

/// Estado persistido ao lado do cofre em cache.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CacheState {
    last_rev: Option<Revision>,
    /// Há alterações locais que ainda não chegaram ao servidor.
    dirty: bool,
}

/// Conteúdo recuperado do cache.
#[derive(Debug, Clone)]
pub struct CachedVault {
    /// Bytes do `.kdbx` (criptografados).
    pub bytes: Vec<u8>,
    /// Última revisão do servidor vista antes de ficar offline.
    pub last_rev: Option<Revision>,
    /// Alterações offline ainda não enviadas.
    pub dirty: bool,
}

/// Cache em `<dir>/<id>.kdbx` + `<dir>/<id>.state.json`.
#[derive(Debug, Clone)]
pub struct OfflineCache {
    dir: PathBuf,
    id: String,
}

impl OfflineCache {
    /// `id` deve ser um identificador estável do perfil (apenas `[A-Za-z0-9_-]` é mantido).
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>, id: &str) -> Self {
        let id = id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        Self {
            dir: dir.into(),
            id,
        }
    }

    fn vault_path(&self) -> PathBuf {
        self.dir.join(format!("{}.kdbx", self.id))
    }

    fn state_path(&self) -> PathBuf {
        self.dir.join(format!("{}.state.json", self.id))
    }

    /// Grava o cofre e o estado de forma atômica (estado por último: se cair no meio, o cofre
    /// novo com estado antigo é seguro porque o merge é idempotente).
    pub fn store(&self, bytes: &[u8], last_rev: Option<&Revision>, dirty: bool) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        write_atomic(&self.vault_path(), bytes)?;
        let state = CacheState {
            last_rev: last_rev.cloned(),
            dirty,
        };
        write_atomic(
            &self.state_path(),
            &serde_json::to_vec(&state).map_err(std::io::Error::other)?,
        )
    }

    /// Atualiza só o estado (ex.: limpar `dirty` depois de enviar).
    pub fn mark(&self, last_rev: Option<&Revision>, dirty: bool) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        let state = CacheState {
            last_rev: last_rev.cloned(),
            dirty,
        };
        write_atomic(
            &self.state_path(),
            &serde_json::to_vec(&state).map_err(std::io::Error::other)?,
        )
    }

    /// Lê o cache, se existir.
    pub fn load(&self) -> Result<Option<CachedVault>> {
        let bytes = match fs::read(self.vault_path()) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let state: CacheState = fs::read(self.state_path())
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default();
        Ok(Some(CachedVault {
            bytes,
            last_rev: state.last_rev,
            dirty: state.dirty,
        }))
    }

    /// Apaga o cache (ao remover o perfil).
    pub fn clear(&self) {
        let _ = fs::remove_file(self.vault_path());
        let _ = fs::remove_file(self.state_path());
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)?;
    Ok(())
}
