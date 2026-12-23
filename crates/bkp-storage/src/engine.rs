//! Ciclo de sincronização: ler remoto → mesclar → gravar condicionalmente.

use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use bkp_core::{MergeReport, Vault};
use secrecy::SecretString;

use crate::{OfflineCache, Result, Revision, Storage, StorageError, WriteOutcome};

/// Tentativas máximas quando o remoto muda no meio do ciclo.
const MAX_ATTEMPTS: usize = 5;

/// Intervalo máximo sem atualizar o registro deste dispositivo no cofre (heartbeat).
const HEARTBEAT_SECS: i64 = 12 * 60 * 60;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Como este dispositivo aparece no registro de dispositivos do cofre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceIdentity {
    /// Identificador estável da instalação (UUID).
    pub id: String,
    /// Nome exibido.
    pub name: String,
    /// `linux`, `windows`, `macos`, `android`, `cli`…
    pub platform: String,
    /// Versão do app.
    pub app_version: String,
}

/// Situação do sync, para indicadores na interface.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncState {
    /// Último ciclo que falou com o armazenamento com sucesso (Unix, segundos).
    pub last_success_at: Option<i64>,
    /// Há alterações offline esperando para serem enviadas.
    pub pending: bool,
    /// Mensagem do último ciclo que falhou (limpa quando um ciclo seguinte tem sucesso).
    pub last_error: Option<String>,
    /// Resultado do último ciclo.
    pub last_status: Option<SyncStatus>,
}

/// Chave composta do cofre, necessária para abrir o remoto e regravar.
#[derive(Clone, Default)]
pub struct Credentials {
    /// Senha mestra.
    pub password: Option<SecretString>,
    /// Conteúdo do arquivo-chave.
    pub keyfile: Option<Vec<u8>>,
}

/// O que o ciclo fez.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncStatus {
    /// Remoto e local já estavam em dia; nada foi lido nem gravado.
    UpToDate,
    /// Só trouxe novidades do remoto.
    Pulled,
    /// Gravou o remoto (com ou sem novidades trazidas).
    Pushed,
    /// Sem acesso ao armazenamento: as alterações ficaram no cache local e serão enviadas depois.
    Offline,
}

/// De onde o cofre foi aberto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenSource {
    /// Do armazenamento (servidor/arquivo).
    Remote,
    /// Do cache local, porque o armazenamento estava indisponível.
    Cache,
}

/// Resultado de um ciclo de sincronização.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncReport {
    /// Resumo (acumulado) do que entrou no cofre local.
    pub merge: MergeReport,
    /// Estado final.
    pub status: SyncStatus,
    /// Cópias conflitantes (`*.sync-conflict-*`) incorporadas.
    pub siblings_merged: usize,
}

/// Motor de sincronização para um cofre em um [`Storage`].
pub struct SyncEngine<S: Storage> {
    storage: S,
    last_rev: Option<Revision>,
    backup_dir: Option<PathBuf>,
    backups_to_keep: usize,
    cache: Option<OfflineCache>,
    /// Há alterações locais (feitas offline) que ainda precisam ir para o armazenamento.
    pending_dirty: bool,
    /// Identificador do cofre que este motor sincroniza; arquivos de outro cofre são recusados.
    vault_id: Option<String>,
    device: Option<DeviceIdentity>,
    state: SyncState,
}

impl<S: Storage> SyncEngine<S> {
    /// `last_rev` é a revisão vista no fim do último ciclo (use a que o `open` devolveu).
    pub fn new(storage: S, last_rev: Option<Revision>) -> Self {
        Self {
            storage,
            last_rev,
            backup_dir: None,
            backups_to_keep: 10,
            cache: None,
            pending_dirty: false,
            vault_id: None,
            device: None,
            state: SyncState::default(),
        }
    }

    /// Registra este dispositivo no cofre a cada gravação (e a cada 12 h, mesmo sem alterações).
    #[must_use]
    pub fn with_device(mut self, device: DeviceIdentity) -> Self {
        self.set_device(device);
        self
    }

    /// Como [`with_device`](Self::with_device), para um motor já em uso.
    pub fn set_device(&mut self, device: DeviceIdentity) {
        self.device = Some(device);
    }

    /// Identificador do cofre sincronizado (aprendido ao abrir ou no primeiro ciclo).
    pub fn vault_id(&self) -> Option<&str> {
        self.vault_id.as_deref()
    }

    /// Situação atual do sync.
    pub fn state(&self) -> SyncState {
        SyncState {
            pending: self.pending_dirty,
            ..self.state.clone()
        }
    }

    /// Confere se o cofre aberto é o esperado (id guardado no perfil) e passa a exigi-lo nos
    /// ciclos seguintes. Com `expected = None` (perfil antigo), só aprende o id do cofre aberto.
    pub fn expect_vault(&mut self, vault: &Vault, expected: Option<&str>) -> Result<()> {
        let found = vault.vault_id();
        if let Some(expected) = expected
            && expected != found
        {
            return Err(StorageError::VaultMismatch {
                expected: expected.to_owned(),
                found,
            });
        }
        self.vault_id = Some(found);
        Ok(())
    }

    fn check_vault(&self, other: &Vault) -> Result<()> {
        match &self.vault_id {
            Some(expected) if *expected != other.vault_id() => Err(StorageError::VaultMismatch {
                expected: expected.clone(),
                found: other.vault_id(),
            }),
            _ => Ok(()),
        }
    }

    /// `true` se o registro deste dispositivo no cofre está ausente ou velho.
    fn heartbeat_due(&self, vault: &Vault) -> bool {
        self.device.as_ref().is_some_and(|d| {
            vault
                .device_last_sync(&d.id)
                .is_none_or(|t| now_secs() - t >= HEARTBEAT_SECS)
        })
    }

    /// Mantém uma cópia local para abrir e editar offline.
    #[must_use]
    pub fn with_cache(mut self, cache: OfflineCache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// `true` se há alterações offline esperando para serem enviadas.
    pub fn has_pending_changes(&self) -> bool {
        self.pending_dirty
    }

    /// Guarda as últimas `keep` versões do remoto em `dir` antes de sobrescrevê-lo.
    #[must_use]
    pub fn with_backups(mut self, dir: PathBuf, keep: usize) -> Self {
        self.backup_dir = Some(dir);
        self.backups_to_keep = keep;
        self
    }

    /// Armazenamento subjacente.
    pub fn storage(&self) -> &S {
        &self.storage
    }

    /// Última revisão sincronizada.
    pub fn last_revision(&self) -> Option<&Revision> {
        self.last_rev.as_ref()
    }

    /// `true` se o remoto mudou desde o último ciclo (barato; usado por watcher/polling).
    pub fn remote_changed(&self) -> Result<bool> {
        Ok(self.storage.revision()? != self.last_rev)
    }

    /// `true` se vale rodar um ciclo: o arquivo mudou ou há cópias conflitantes (Syncthing etc.).
    pub fn needs_sync(&self) -> Result<bool> {
        if self.pending_dirty {
            // Também consulta o armazenamento: se continuar offline, devolve o erro (e não "precisa").
            self.storage.revision()?;
            return Ok(true);
        }
        Ok(self.remote_changed()? || !self.storage.list_conflict_siblings()?.is_empty())
    }

    /// Abre o cofre do armazenamento e registra a revisão lida.
    pub fn open(storage: S, creds: &Credentials) -> Result<(Vault, Self)> {
        let (bytes, rev) = storage.read()?;
        let vault =
            Vault::open_from_bytes(&bytes, creds.password.clone(), creds.keyfile.as_deref())?;
        let mut engine = Self::new(storage, Some(rev));
        engine.vault_id = Some(vault.vault_id());
        Ok((vault, engine))
    }

    /// Como [`open`](Self::open), mas com cache offline: se o armazenamento estiver indisponível,
    /// abre a última cópia local; se houver alterações offline pendentes, mescla-as no cofre aberto.
    pub fn open_cached(
        storage: S,
        creds: &Credentials,
        cache: OfflineCache,
    ) -> Result<(Vault, Self, OpenSource)> {
        let cached = cache.load()?;
        let open = |bytes: &[u8]| {
            Vault::open_from_bytes(bytes, creds.password.clone(), creds.keyfile.as_deref())
        };
        match storage.read() {
            Ok((bytes, rev)) => {
                let mut vault = open(&bytes)?;
                let mut pending = false;
                if let Some(c) = cached.as_ref().filter(|c| c.dirty) {
                    vault.merge(&open(&c.bytes)?)?;
                    pending = true;
                }
                if !pending {
                    // Falha ao gravar o cache não impede de abrir.
                    let _ = cache.store(&bytes, Some(&rev), false);
                }
                let mut engine = Self::new(storage, Some(rev)).with_cache(cache);
                engine.pending_dirty = pending;
                engine.vault_id = Some(vault.vault_id());
                Ok((vault, engine, OpenSource::Remote))
            }
            Err(e) if e.is_unavailable() => {
                let c = cached.ok_or(e)?;
                let vault = open(&c.bytes)?;
                let mut engine = Self::new(storage, c.last_rev).with_cache(cache);
                engine.pending_dirty = c.dirty;
                engine.vault_id = Some(vault.vault_id());
                Ok((vault, engine, OpenSource::Cache))
            }
            Err(e) => Err(e),
        }
    }

    /// Executa um ciclo. `dirty` indica que o cofre local tem alterações ainda não gravadas no remoto.
    pub fn sync(
        &mut self,
        vault: &mut Vault,
        creds: &Credentials,
        dirty: bool,
    ) -> Result<SyncReport> {
        let dirty = dirty || self.pending_dirty;
        let result = self.sync_inner_tracked(vault, creds, dirty);
        match &result {
            Ok(r) => {
                self.state.last_status = Some(r.status);
                self.state.last_error = None;
                if r.status != SyncStatus::Offline {
                    self.state.last_success_at = Some(now_secs());
                }
            }
            Err(e) => self.state.last_error = Some(e.to_string()),
        }
        result
    }

    fn sync_inner_tracked(
        &mut self,
        vault: &mut Vault,
        creds: &Credentials,
        dirty: bool,
    ) -> Result<SyncReport> {
        match self.sync_inner(vault, creds, dirty) {
            Ok((report, remote_bytes)) => {
                if let Some(cache) = &self.cache {
                    // Melhor esforço: o cache nunca faz o sync falhar.
                    let _ = match &remote_bytes {
                        Some(bytes) => cache.store(bytes, self.last_rev.as_ref(), false),
                        None if self.pending_dirty => cache.mark(self.last_rev.as_ref(), false),
                        None => Ok(()),
                    };
                }
                self.pending_dirty = false;
                Ok(report)
            }
            Err(e) if e.is_unavailable() && self.cache.is_some() => {
                if dirty && let Some(cache) = &self.cache {
                    let bytes =
                        vault.save_to_bytes(creds.password.clone(), creds.keyfile.as_deref())?;
                    cache.store(&bytes, self.last_rev.as_ref(), true)?;
                    self.pending_dirty = true;
                }
                Ok(SyncReport {
                    merge: MergeReport::default(),
                    status: SyncStatus::Offline,
                    siblings_merged: 0,
                })
            }
            Err(e) => Err(e),
        }
    }

    /// Devolve também os bytes que agora representam o remoto (para atualizar o cache).
    fn sync_inner(
        &mut self,
        vault: &mut Vault,
        creds: &Credentials,
        dirty: bool,
    ) -> Result<(SyncReport, Option<Vec<u8>>)> {
        let mut total = MergeReport::default();
        let mut siblings_merged = 0usize;
        let mut dirty = dirty;
        if self.vault_id.is_none() {
            self.vault_id = Some(vault.vault_id());
        }
        self.check_vault(vault)?;

        for _ in 0..MAX_ATTEMPTS {
            let current = self.storage.revision()?;
            let siblings = self.storage.list_conflict_siblings()?;
            let heartbeat = self.heartbeat_due(vault);

            if !dirty
                && !heartbeat
                && siblings.is_empty()
                && current.is_some()
                && current == self.last_rev
            {
                return Ok((
                    SyncReport {
                        merge: total,
                        status: SyncStatus::UpToDate,
                        siblings_merged,
                    },
                    None,
                ));
            }

            let mut remote_bytes: Option<Vec<u8>> = None;
            let mut read_rev = current.clone();
            if current.is_some() {
                let (bytes, rev) = self.storage.read()?;
                let remote = Vault::open_from_bytes(
                    &bytes,
                    creds.password.clone(),
                    creds.keyfile.as_deref(),
                )?;
                self.check_vault(&remote)?;
                accumulate(&mut total, &vault.merge(&remote)?);
                read_rev = Some(rev);
                remote_bytes = Some(bytes);
            }

            let mut absorbed = Vec::new();
            for sib in &siblings {
                let bytes = self.storage.read_sibling(sib)?;
                let other = Vault::open_from_bytes(
                    &bytes,
                    creds.password.clone(),
                    creds.keyfile.as_deref(),
                )?;
                self.check_vault(&other)?;
                accumulate(&mut total, &vault.merge(&other)?);
                absorbed.push(sib.clone());
            }

            let must_write = dirty || heartbeat || !absorbed.is_empty() || read_rev.is_none();
            if !must_write {
                self.last_rev = read_rev;
                let status = if total.changed() {
                    SyncStatus::Pulled
                } else {
                    SyncStatus::UpToDate
                };
                return Ok((
                    SyncReport {
                        merge: total,
                        status,
                        siblings_merged,
                    },
                    remote_bytes,
                ));
            }

            if let Some(d) = &self.device {
                vault.register_device(&d.id, &d.name, &d.platform, &d.app_version)?;
            }
            let out = vault.save_to_bytes(creds.password.clone(), creds.keyfile.as_deref())?;
            if let Some(old) = &remote_bytes {
                self.backup(old);
            }
            match self.storage.write_if_match(&out, read_rev.as_ref())? {
                WriteOutcome::Written(rev) => {
                    self.last_rev = Some(rev);
                    for sib in &absorbed {
                        // Falha ao arquivar não invalida o sync; o merge é idempotente.
                        let _ = self.storage.archive_sibling(sib);
                    }
                    siblings_merged += absorbed.len();
                    return Ok((
                        SyncReport {
                            merge: total,
                            status: SyncStatus::Pushed,
                            siblings_merged,
                        },
                        Some(out),
                    ));
                }
                WriteOutcome::Conflict => {
                    // O remoto mudou entre a leitura e a escrita: refaz o ciclo com o que já mesclamos.
                    dirty = true;
                }
            }
        }
        Err(StorageError::TooManyConflicts)
    }

    /// Cópia de segurança best-effort do conteúdo remoto prestes a ser sobrescrito.
    fn backup(&self, bytes: &[u8]) {
        let Some(dir) = &self.backup_dir else { return };
        if fs::create_dir_all(dir).is_err() {
            return;
        }
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let _ = fs::write(dir.join(format!("{ts:020}.kdbx.bak")), bytes);

        if let Ok(rd) = fs::read_dir(dir) {
            let mut files: Vec<_> = rd
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(".kdbx.bak"))
                .map(|e| e.path())
                .collect();
            files.sort();
            let excess = files.len().saturating_sub(self.backups_to_keep);
            for old in files.into_iter().take(excess) {
                let _ = fs::remove_file(old);
            }
        }
    }
}

fn accumulate(total: &mut MergeReport, step: &MergeReport) {
    total.added += step.added;
    total.updated += step.updated;
    total.deleted += step.deleted;
    total.moved += step.moved;
    total.unchanged += step.unchanged;
}
