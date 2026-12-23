//! Fachada UniFFI sobre `bkp-core` e `bkp-passkey` para clientes nativos (Android/Kotlin).

pub mod dto;
pub mod error;

use std::sync::{Arc, Mutex};

use bkp_core::{
    EntrySummary, Vault, analyze_health, generate_passphrase as core_generate_passphrase,
    generate_password as core_generate_password,
};
use bkp_passkey::{
    GetAssertionRequest, PASSKEY_TAG, create_credential, find_in_vault, get_assertion,
    store_in_vault, update_sign_count_in_vault,
};
use bkp_storage::{
    Credentials, OfflineCache, OpenSource, Sftp, SftpAuth, SftpConfig, Storage, SyncEngine, WebDav,
    WebDavConfig,
};
use secrecy::{ExposeSecret, SecretString};
use uuid::Uuid;
use zeroize::Zeroizing;

pub use dto::*;
pub use error::BkpError;

uniffi::setup_scaffolding!();

struct VaultSession {
    vault: Vault,
    password: Option<SecretString>,
    keyfile_bytes: Option<Zeroizing<Vec<u8>>>,
    /// Presente quando o cofre vive em um servidor WebDAV.
    remote: Option<RemoteSync>,
}

struct RemoteSync {
    engine: SyncEngine<Box<dyn Storage>>,
    opened_offline: bool,
}

impl VaultSession {
    fn credentials(&self) -> Credentials {
        Credentials {
            password: self.password.clone(),
            keyfile: self.keyfile_bytes.as_deref().cloned(),
        }
    }
}

fn webdav_from(profile: &WebDavProfileDto, backend_password: String) -> Result<WebDav, BkpError> {
    Ok(WebDav::new(&WebDavConfig {
        url: profile.url.clone(),
        username: profile.username.clone(),
        password: SecretString::from(backend_password),
        allow_insecure_http: profile.allow_insecure_http,
    })?)
}

fn sftp_from(profile: &SftpProfileDto, secret: String) -> Result<Sftp, BkpError> {
    let secret = (!secret.is_empty()).then(|| SecretString::from(secret));
    let auth = if profile.private_key.trim().is_empty() {
        SftpAuth::Password(secret.unwrap_or_else(|| SecretString::from(String::new())))
    } else {
        SftpAuth::Key {
            private_key: SecretString::from(profile.private_key.clone()),
            passphrase: secret,
        }
    };
    Ok(Sftp::new(SftpConfig {
        host: profile.host.clone(),
        port: profile.port,
        username: profile.username.clone(),
        auth,
        path: profile.path.clone(),
        host_key: Some(profile.host_key.clone()).filter(|k| !k.is_empty()),
    })?)
}

/// Handle thread-safe para um cofre `.kdbx` aberto em memória.
#[derive(uniffi::Object)]
pub struct VaultHandle {
    session: Mutex<Option<VaultSession>>,
}

#[uniffi::export]
impl VaultHandle {
    /// Abre um cofre `.kdbx` a partir dos bytes crus, senha opcional e arquivo-chave opcional.
    #[uniffi::constructor]
    pub fn open(
        bytes: Vec<u8>,
        password: Option<String>,
        keyfile_bytes: Option<Vec<u8>>,
    ) -> Result<Arc<Self>, BkpError> {
        let secret_pw = password.filter(|p| !p.is_empty()).map(SecretString::from);
        let kf = keyfile_bytes.filter(|b| !b.is_empty()).map(Zeroizing::new);
        let vault =
            Vault::open_from_bytes(&bytes, secret_pw.clone(), kf.as_deref().map(Vec::as_slice))?;
        Ok(Arc::new(Self {
            session: Mutex::new(Some(VaultSession {
                vault,
                password: secret_pw,
                keyfile_bytes: kf,
                remote: None,
            })),
        }))
    }

    /// Cria um novo cofre KDBX 4 em memória com as credenciais informadas.
    #[uniffi::constructor]
    pub fn create(
        name: Option<String>,
        password: Option<String>,
        keyfile_bytes: Option<Vec<u8>>,
    ) -> Result<Arc<Self>, BkpError> {
        let secret_pw = password.filter(|p| !p.is_empty()).map(SecretString::from);
        let kf = keyfile_bytes.filter(|b| !b.is_empty()).map(Zeroizing::new);
        if secret_pw.is_none() && kf.is_none() {
            return Err(BkpError::WrongKey);
        }
        let vault = Vault::create(name.as_deref());
        Ok(Arc::new(Self {
            session: Mutex::new(Some(VaultSession {
                vault,
                password: secret_pw,
                keyfile_bytes: kf,
                remote: None,
            })),
        }))
    }

    /// Abre um cofre em servidor WebDAV/Nextcloud. Se o servidor estiver indisponível, abre a última
    /// cópia em `cache_dir` (consulte [`opened_offline`](Self::opened_offline)).
    #[uniffi::constructor]
    pub fn open_webdav(
        profile: WebDavProfileDto,
        backend_password: String,
        cache_dir: String,
        password: Option<String>,
        keyfile_bytes: Option<Vec<u8>>,
    ) -> Result<Arc<Self>, BkpError> {
        let secret_pw = password.filter(|p| !p.is_empty()).map(SecretString::from);
        let kf = keyfile_bytes.filter(|b| !b.is_empty()).map(Zeroizing::new);
        let creds = Credentials {
            password: secret_pw.clone(),
            keyfile: kf.as_deref().cloned(),
        };
        let storage: Box<dyn Storage> = Box::new(webdav_from(&profile, backend_password)?);
        let cache = OfflineCache::new(cache_dir, &profile.id);
        let (vault, engine, source) = SyncEngine::open_cached(storage, &creds, cache)?;
        Ok(Arc::new(Self {
            session: Mutex::new(Some(VaultSession {
                vault,
                password: secret_pw,
                keyfile_bytes: kf,
                remote: Some(RemoteSync {
                    engine,
                    opened_offline: source == OpenSource::Cache,
                }),
            })),
        }))
    }

    /// Abre um cofre em servidor SFTP (mesmo comportamento offline de [`open_webdav`](Self::open_webdav)).
    #[uniffi::constructor]
    pub fn open_sftp(
        profile: SftpProfileDto,
        backend_secret: String,
        cache_dir: String,
        password: Option<String>,
        keyfile_bytes: Option<Vec<u8>>,
    ) -> Result<Arc<Self>, BkpError> {
        let secret_pw = password.filter(|p| !p.is_empty()).map(SecretString::from);
        let kf = keyfile_bytes.filter(|b| !b.is_empty()).map(Zeroizing::new);
        let creds = Credentials {
            password: secret_pw.clone(),
            keyfile: kf.as_deref().cloned(),
        };
        let storage: Box<dyn Storage> = Box::new(sftp_from(&profile, backend_secret)?);
        let cache = OfflineCache::new(cache_dir, &profile.id);
        let (vault, engine, source) = SyncEngine::open_cached(storage, &creds, cache)?;
        Ok(Arc::new(Self {
            session: Mutex::new(Some(VaultSession {
                vault,
                password: secret_pw,
                keyfile_bytes: kf,
                remote: Some(RemoteSync {
                    engine,
                    opened_offline: source == OpenSource::Cache,
                }),
            })),
        }))
    }

    /// Indica se o cofre vive em um servidor.
    #[must_use]
    pub fn is_remote(&self) -> bool {
        self.session
            .lock()
            .is_ok_and(|g| g.as_ref().is_some_and(|s| s.remote.is_some()))
    }

    /// `true` se foi aberto da cópia local por falta de conexão.
    #[must_use]
    pub fn opened_offline(&self) -> bool {
        self.session.lock().is_ok_and(|g| {
            g.as_ref()
                .and_then(|s| s.remote.as_ref())
                .is_some_and(|r| r.opened_offline)
        })
    }

    /// `true` se há alterações feitas offline esperando para subir.
    #[must_use]
    pub fn has_pending_changes(&self) -> bool {
        self.session.lock().is_ok_and(|g| {
            g.as_ref()
                .and_then(|s| s.remote.as_ref())
                .is_some_and(|r| r.engine.has_pending_changes())
        })
    }

    /// Consulta barata: o servidor mudou (ou há algo pendente)? Falha se estiver sem conexão.
    pub fn remote_needs_sync(&self) -> Result<bool, BkpError> {
        self.with_session(|s| {
            let remote = s.remote.as_ref().ok_or_else(|| BkpError::InvalidInput {
                msg: "o cofre não está em um servidor".to_owned(),
            })?;
            Ok(remote.engine.needs_sync()?)
        })
    }

    /// Sincroniza com o servidor: mescla o que mudou lá e, se `dirty` (ou houver pendências offline),
    /// grava de volta com `If-Match`. Sem conexão devolve `Offline` e guarda as alterações no cache.
    pub fn sync_remote(&self, dirty: bool) -> Result<SyncReportDto, BkpError> {
        self.with_session_mut(|s| {
            let creds = s.credentials();
            let VaultSession { vault, remote, .. } = s;
            let remote = remote.as_mut().ok_or_else(|| BkpError::InvalidInput {
                msg: "o cofre não está em um servidor".to_owned(),
            })?;
            let report = remote.engine.sync(vault, &creds, dirty)?;
            remote.opened_offline = false;
            Ok(SyncReportDto::from(report))
        })
    }

    /// Identificador do cofre (igual em todas as cópias dele); guarde-o no perfil do servidor.
    pub fn vault_id(&self) -> Result<String, BkpError> {
        self.with_session(|s| Ok(s.vault.vault_id()))
    }

    /// Configura o sync deste handle: identidade do dispositivo e, se o perfil já tiver, o id
    /// esperado do cofre. Chame logo após abrir. Falha com `VaultMismatch` se o cofre aberto for
    /// outro (descarte o handle). Em cofres locais só registra o dispositivo no cofre.
    pub fn configure_sync(
        &self,
        device: DeviceIdentityDto,
        expected_vault_id: Option<String>,
    ) -> Result<(), BkpError> {
        self.with_session_mut(|s| {
            let VaultSession { vault, remote, .. } = s;
            if let Some(r) = remote.as_mut() {
                r.engine.expect_vault(
                    vault,
                    expected_vault_id.as_deref().filter(|v| !v.is_empty()),
                )?;
                r.engine.set_device(bkp_storage::DeviceIdentity {
                    id: device.id,
                    name: device.name,
                    platform: device.platform,
                    app_version: device.app_version,
                });
            } else if let Some(expected) = expected_vault_id.as_deref().filter(|v| !v.is_empty())
                && expected != vault.vault_id()
            {
                return Err(BkpError::VaultMismatch {
                    expected: expected.to_owned(),
                    found: vault.vault_id(),
                });
            }
            Ok(())
        })
    }

    /// Situação do sync (vazia para cofres locais).
    pub fn sync_state(&self) -> Result<SyncStateDto, BkpError> {
        self.with_session(|s| {
            Ok(s.remote
                .as_ref()
                .map(|r| r.engine.state())
                .unwrap_or_default()
                .into())
        })
    }

    /// Registra este dispositivo no cofre (use antes de `save()` em cofres locais).
    pub fn register_device(&self, device: DeviceIdentityDto) -> Result<(), BkpError> {
        self.with_session_mut(|s| {
            s.vault.register_device(
                &device.id,
                &device.name,
                &device.platform,
                &device.app_version,
            )?;
            Ok(())
        })
    }

    /// Dispositivos que usam este cofre, do que sincronizou há menos tempo para o mais antigo.
    pub fn list_devices(&self) -> Result<Vec<DeviceInfoDto>, BkpError> {
        self.with_session(|s| Ok(s.vault.list_devices().into_iter().map(Into::into).collect()))
    }

    /// Tira um dispositivo da lista. Não revoga acesso: para isso, troque a senha mestra.
    pub fn forget_device(&self, device_id: String) -> Result<(), BkpError> {
        self.with_session_mut(|s| Ok(s.vault.forget_device(&device_id)?))
    }

    /// Serializa e criptografa o cofre atual para gravação via Storage Access Framework.
    pub fn save(&self) -> Result<Vec<u8>, BkpError> {
        self.with_session(|s| {
            s.vault
                .save_to_bytes(
                    s.password.clone(),
                    s.keyfile_bytes.as_deref().map(Vec::as_slice),
                )
                .map_err(BkpError::from)
        })
    }

    /// Bloqueia o cofre descartando e zeroizando credenciais e banco em memória.
    pub fn lock(&self) {
        if let Ok(mut guard) = self.session.lock() {
            *guard = None;
        }
    }

    /// Indica se o cofre já foi bloqueado nesta instância.
    #[must_use]
    pub fn is_locked(&self) -> bool {
        self.session.lock().map_or(true, |guard| guard.is_none())
    }

    /// Retorna o nome configurado nos metadados do cofre.
    pub fn database_name(&self) -> Result<Option<String>, BkpError> {
        self.with_session(|s| Ok(s.vault.database_name().map(str::to_owned)))
    }

    /// Busca entradas usando a sintaxe KeePassXC.
    pub fn search(&self, query: String) -> Result<Vec<EntrySummaryDto>, BkpError> {
        self.with_session(|s| {
            Ok(s.vault
                .search(&query)
                .into_iter()
                .map(EntrySummaryDto::from)
                .collect())
        })
    }

    /// Lista metadados das entradas de um grupo (ou de todo o cofre quando `recursive` é `true`).
    pub fn list_entries(
        &self,
        group_path: Option<String>,
        recursive: bool,
    ) -> Result<Vec<EntrySummaryDto>, BkpError> {
        self.with_session(|s| {
            let entries = s.vault.list(group_path.as_deref(), recursive)?;
            Ok(entries.into_iter().map(EntrySummaryDto::from).collect())
        })
    }

    /// Retorna a árvore completa de grupos do cofre.
    pub fn group_tree(&self) -> Result<GroupNodeDto, BkpError> {
        self.with_session(|s| Ok(GroupNodeDto::from(s.vault.group_tree())))
    }

    /// Retorna detalhes completos de uma entrada sem expor senha nem campos protegidos.
    pub fn entry_details(&self, uuid: String) -> Result<EntryDetailsDto, BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session(|s| {
            let details = s.vault.entry_details(parsed, false)?;
            Ok(EntryDetailsDto::from(details))
        })
    }

    /// Revela explicitamente a senha de uma entrada.
    pub fn reveal_password(&self, uuid: String) -> Result<String, BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session(|s| {
            let secret = s.vault.entry_secret(parsed)?;
            Ok(secret.expose_secret().to_owned())
        })
    }

    /// Revela explicitamente o valor de um campo (protegido ou não) de uma entrada.
    pub fn reveal_field(&self, uuid: String, name: String) -> Result<Option<String>, BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session(|s| {
            let secret = s.vault.entry_field_secret(parsed, &name)?;
            Ok(secret.map(|v| v.expose_secret().to_owned()))
        })
    }

    /// Calcula o código TOTP atual de uma entrada.
    pub fn totp(&self, uuid: String) -> Result<OtpCodeDto, BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session(|s| Ok(OtpCodeDto::from(s.vault.totp_now(parsed)?)))
    }

    /// Lista o histórico de revisões de uma entrada.
    pub fn history(&self, uuid: String) -> Result<Vec<HistoryEntrySummaryDto>, BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session(|s| {
            let list = s.vault.entry_history(parsed)?;
            Ok(list.into_iter().map(HistoryEntrySummaryDto::from).collect())
        })
    }

    /// Restaura uma revisão do histórico de uma entrada.
    pub fn restore_history(&self, uuid: String, index: u32) -> Result<(), BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session_mut(|s| {
            s.vault.restore_history(parsed, index as usize)?;
            Ok(())
        })
    }

    /// Adiciona uma nova entrada e retorna seu UUID.
    pub fn add_entry(&self, input: NewEntryDto) -> Result<String, BkpError> {
        self.with_session_mut(|s| {
            let group_path = input.group_path.clone();
            let uuid = s.vault.add_entry(group_path.as_deref(), input.into())?;
            Ok(uuid.to_string())
        })
    }

    /// Atualiza uma entrada existente preservando a revisão anterior no histórico.
    pub fn update_entry(&self, uuid: String, patch: EntryPatchDto) -> Result<(), BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session_mut(|s| {
            s.vault.edit_entry(parsed, patch.into())?;
            Ok(())
        })
    }

    /// Move uma entrada para a lixeira (`permanent = false`) ou exclui definitivamente.
    pub fn delete_entry(&self, uuid: String, permanent: bool) -> Result<(), BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session_mut(|s| {
            s.vault.delete_entry(parsed, permanent)?;
            Ok(())
        })
    }

    /// Move uma entrada para outro grupo (ou raiz quando `None`).
    pub fn move_entry(
        &self,
        uuid: String,
        target_group_path: Option<String>,
    ) -> Result<(), BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session_mut(|s| {
            s.vault.move_entry(parsed, target_group_path.as_deref())?;
            Ok(())
        })
    }

    /// Cria um grupo (e intermediários ausentes) no caminho informado.
    pub fn create_group(&self, group_path: String) -> Result<String, BkpError> {
        self.with_session_mut(|s| {
            let uuid = s.vault.create_group(&group_path)?;
            Ok(uuid.to_string())
        })
    }

    /// Anexa um arquivo binário protegido a uma entrada.
    pub fn add_attachment(
        &self,
        uuid: String,
        name: String,
        data: Vec<u8>,
    ) -> Result<(), BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session_mut(|s| {
            s.vault.add_attachment(parsed, &name, data)?;
            Ok(())
        })
    }

    /// Lê os bytes de um anexo pelo nome.
    pub fn get_attachment(&self, uuid: String, name: String) -> Result<Vec<u8>, BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session(|s| Ok(s.vault.get_attachment(parsed, &name)?))
    }

    /// Remove um anexo pelo nome.
    pub fn remove_attachment(&self, uuid: String, name: String) -> Result<(), BkpError> {
        let parsed = parse_uuid(&uuid)?;
        self.with_session_mut(|s| {
            s.vault.remove_attachment(parsed, &name)?;
            Ok(())
        })
    }

    /// Mescla alterações de outro arquivo `.kdbx` (em bytes) neste cofre usando resolução por UUID/timestamp.
    pub fn merge_from_bytes(
        &self,
        other_bytes: Vec<u8>,
        password: Option<String>,
        keyfile_bytes: Option<Vec<u8>>,
    ) -> Result<MergeReportDto, BkpError> {
        let secret_pw = password.filter(|p| !p.is_empty()).map(SecretString::from);
        let kf = keyfile_bytes.filter(|b| !b.is_empty());
        let other = Vault::open_from_bytes(&other_bytes, secret_pw, kf.as_deref())?;
        self.with_session_mut(|s| Ok(MergeReportDto::from(s.vault.merge(&other)?)))
    }

    /// Busca entradas compatíveis com um domínio web ou nome de pacote Android (para Autofill).
    pub fn find_by_url_or_package(
        &self,
        domain: Option<String>,
        package_name: Option<String>,
    ) -> Result<Vec<EntrySummaryDto>, BkpError> {
        let clean_domain = domain
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(str::to_ascii_lowercase);
        let clean_pkg = package_name
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_ascii_lowercase);

        self.with_session(|s| {
            let entries = s.vault.list(None, true)?;
            let mut matched = Vec::new();

            for summary in entries {
                if is_in_recycle_bin(&s.vault, &summary) {
                    continue;
                }
                let pkg_hit = clean_pkg
                    .as_deref()
                    .is_some_and(|pkg| entry_matches_package(&s.vault, &summary, pkg));
                let domain_hit = clean_domain
                    .as_deref()
                    .is_some_and(|dom| entry_matches_domain(&summary.url, dom));

                if pkg_hit || domain_hit {
                    matched.push(EntrySummaryDto::from(summary));
                }
            }

            Ok(matched)
        })
    }

    /// Cria uma nova passkey WebAuthn e armazena no cofre no formato KeePassXC (`KPEX_PASSKEY_*`).
    pub fn passkey_create(
        &self,
        req: PasskeyCreateRequestDto,
    ) -> Result<PasskeyCreateResultDto, BkpError> {
        let create_req = (&req).into();
        let (record, response) = create_credential(&create_req)?;
        self.with_session_mut(|s| {
            let entry_uuid = store_in_vault(&mut s.vault, req.group_path.as_deref(), &record)?;
            Ok(PasskeyCreateResultDto::from_parts(entry_uuid, response))
        })
    }

    /// Assina uma asserção WebAuthn para o `rp_id` informado e incrementa o `sign_count` no cofre.
    pub fn passkey_get_assertion(
        &self,
        rp_id: String,
        allow_ids: Vec<String>,
        client_data_hash_b64: String,
        user_verified: bool,
    ) -> Result<PasskeyAssertionResultDto, BkpError> {
        self.with_session_mut(|s| {
            let mut matches = find_in_vault(&s.vault, &rp_id, &allow_ids);
            let Some((entry_uuid, mut record)) = matches.drain(..).next() else {
                return Err(BkpError::NotFound {
                    msg: format!("nenhuma passkey para '{rp_id}'"),
                });
            };
            let req = GetAssertionRequest {
                rp_id,
                client_data_hash_b64,
                user_verified,
            };
            let res = get_assertion(&mut record, &req)?;
            update_sign_count_in_vault(&mut s.vault, entry_uuid, &record)?;
            Ok(PasskeyAssertionResultDto::from_parts(entry_uuid, res))
        })
    }

    /// Lista passkeys armazenadas no cofre (filtradas por `rp_id` quando fornecido).
    pub fn passkey_list(&self, rp_id: Option<String>) -> Result<Vec<PasskeyInfoDto>, BkpError> {
        self.with_session(|s| {
            if let Some(rp) = rp_id.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
                return Ok(find_in_vault(&s.vault, rp, &[])
                    .into_iter()
                    .map(|(uuid, rec)| PasskeyInfoDto::from_parts(uuid, rec))
                    .collect());
            }

            let entries = s.vault.list(None, true)?;
            let mut out = Vec::new();
            let mut seen_rps = Vec::new();
            for summary in entries {
                if !summary.tags.iter().any(|t| t == PASSKEY_TAG) {
                    continue;
                }
                if let Ok(Some(rp_secret)) = s
                    .vault
                    .entry_field_secret(summary.uuid, "KPEX_PASSKEY_RELYING_PARTY")
                {
                    let rp = rp_secret.expose_secret().to_owned();
                    if !seen_rps.contains(&rp) {
                        seen_rps.push(rp.clone());
                        for (uuid, rec) in find_in_vault(&s.vault, &rp, &[]) {
                            out.push(PasskeyInfoDto::from_parts(uuid, rec));
                        }
                    }
                }
            }
            Ok(out)
        })
    }

    /// Executa análise de saúde das senhas do cofre (`zxcvbn` + reutilização).
    pub fn analyze_health(&self) -> Result<HealthReportDto, BkpError> {
        self.with_session(|s| Ok(HealthReportDto::from(analyze_health(&s.vault))))
    }
}

impl VaultHandle {
    fn with_session<T>(
        &self,
        f: impl FnOnce(&VaultSession) -> Result<T, BkpError>,
    ) -> Result<T, BkpError> {
        let guard = self.session.lock().map_err(|_| BkpError::Locked)?;
        let session = guard.as_ref().ok_or(BkpError::Locked)?;
        f(session)
    }

    fn with_session_mut<T>(
        &self,
        f: impl FnOnce(&mut VaultSession) -> Result<T, BkpError>,
    ) -> Result<T, BkpError> {
        let mut guard = self.session.lock().map_err(|_| BkpError::Locked)?;
        let session = guard.as_mut().ok_or(BkpError::Locked)?;
        f(session)
    }
}

/// Confere URL e credenciais de um servidor WebDAV: o arquivo `.kdbx` precisa existir.
#[uniffi::export]
pub fn test_webdav_connection(
    profile: WebDavProfileDto,
    backend_password: String,
) -> Result<(), BkpError> {
    let dav = webdav_from(&profile, backend_password)?;
    match dav.revision()? {
        Some(_) => Ok(()),
        None => Err(BkpError::NotFound {
            msg: "o servidor respondeu, mas o arquivo não existe nesse caminho".to_owned(),
        }),
    }
}

/// Confere host, credenciais e caminho de um servidor SFTP: o arquivo `.kdbx` precisa existir.
#[uniffi::export]
pub fn test_sftp_connection(
    profile: SftpProfileDto,
    backend_secret: String,
) -> Result<(), BkpError> {
    match sftp_from(&profile, backend_secret)?.revision()? {
        Some(_) => Ok(()),
        None => Err(BkpError::NotFound {
            msg: "o servidor respondeu, mas o arquivo não existe nesse caminho".to_owned(),
        }),
    }
}

/// Impressão digital SHA-256 (`SHA256:...`) da chave apresentada pelo servidor SSH, para o
/// usuário conferir antes de confiar nela.
#[uniffi::export]
pub fn fetch_sftp_host_key(host: String, port: u16) -> Result<String, BkpError> {
    Ok(bkp_storage::fetch_host_key(host.trim(), port)?)
}

/// Converte uma chave Base32 ou URI TOTP no campo protegido do KeePass.
#[uniffi::export]
pub fn totp_setup_field(input: String) -> Result<CustomFieldInputDto, BkpError> {
    let input = Zeroizing::new(input);
    let value = bkp_core::totp::normalize_totp_setup(&input)?;
    Ok(CustomFieldInputDto {
        name: keepass::db::fields::OTP.to_owned(),
        value: value.expose_secret().to_owned(),
        protected: true,
    })
}

/// Gera uma senha aleatória usando o CSPRNG do sistema operacional.
#[uniffi::export]
pub fn generate_password(opts: PasswordOptionsDto) -> Result<String, BkpError> {
    let pw = core_generate_password(&opts.into())?;
    Ok(pw.expose_secret().to_owned())
}

/// Gera uma passphrase aleatória usando a wordlist EFF embutida.
#[uniffi::export]
pub fn generate_passphrase(words: u32, separator: String) -> Result<String, BkpError> {
    let phrase = core_generate_passphrase(words as usize, &separator)?;
    Ok(phrase.expose_secret().to_owned())
}

fn parse_uuid(raw: &str) -> Result<Uuid, BkpError> {
    Uuid::parse_str(raw.trim()).map_err(|e| BkpError::InvalidInput {
        msg: format!("UUID inválido '{raw}': {e}"),
    })
}

fn is_in_recycle_bin(vault: &Vault, summary: &EntrySummary) -> bool {
    fn find_recycle_path(node: &bkp_core::GroupNode) -> Option<String> {
        if node.is_recycle_bin {
            return Some(node.path.clone());
        }
        node.children.iter().find_map(find_recycle_path)
    }
    let tree = vault.group_tree();
    find_recycle_path(&tree).is_some_and(|recycle_path| {
        !recycle_path.is_empty()
            && (summary.group_path == recycle_path
                || summary.group_path.starts_with(&format!("{recycle_path}/")))
    })
}

fn entry_matches_package(vault: &Vault, summary: &EntrySummary, target_pkg: &str) -> bool {
    if let Some(rest) = summary.url.trim().strip_prefix("androidapp://")
        && rest.trim().eq_ignore_ascii_case(target_pkg)
    {
        return true;
    }

    if let Ok(Some(field)) = vault.entry_field_secret(summary.uuid, "AndroidApp") {
        return field
            .expose_secret()
            .split([',', ';', '\n'])
            .map(str::trim)
            .any(|pkg| pkg.eq_ignore_ascii_case(target_pkg));
    }

    false
}

fn entry_matches_domain(raw_url: &str, target_domain: &str) -> bool {
    let Some(entry_host) = extract_host(raw_url) else {
        return false;
    };
    entry_host == target_domain
        || entry_host.ends_with(&format!(".{target_domain}"))
        || target_domain.ends_with(&format!(".{entry_host}"))
}

fn extract_host(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() || trimmed.starts_with("androidapp://") {
        return None;
    }
    let without_scheme = trimmed.split_once("://").map_or(trimmed, |(_, rest)| rest);
    let authority = without_scheme.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = host_port.split(':').next()?.trim().to_ascii_lowercase();
    if host.is_empty() { None } else { Some(host) }
}
