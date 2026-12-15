//! Cofres em servidores WebDAV/Nextcloud: perfis, senha no cofre de segredos do SO e comandos.

use std::{fs, path::PathBuf};

use bkp_storage::{
    Credentials, OfflineCache, OpenSource, Sftp, SftpAuth, SftpConfig, Storage, SyncEngine, WebDav,
    WebDavConfig, fetch_host_key,
};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use crate::{AppState, UnlockedVault, session_data_dir, write_private_file};

/// Servidor salvo (a senha NÃO fica aqui; ver [`secrets`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteProfile {
    pub id: String,
    pub name: String,
    /// URL completa do arquivo `.kdbx`.
    pub url: String,
    pub username: String,
    #[serde(default)]
    pub allow_insecure_http: bool,
    /// A senha do servidor está guardada no cofre de segredos do SO.
    #[serde(default)]
    pub remember_password: bool,
    /// `webdav` (padrão) ou `sftp`.
    #[serde(default = "default_kind")]
    pub kind: String,
    /// SFTP: servidor, porta e caminho do arquivo.
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub path: String,
    /// SFTP: `password` ou `key`.
    #[serde(default = "default_auth")]
    pub auth_method: String,
    /// SFTP: caminho da chave privada (o conteúdo nunca é copiado para a configuração).
    #[serde(default)]
    pub key_path: Option<String>,
    /// SFTP: impressão digital confiada do servidor (`SHA256:...`).
    #[serde(default)]
    pub host_key: Option<String>,
    /// Identificador do cofre neste servidor, aprendido na primeira abertura. Arquivos de outro
    /// cofre passam a ser recusados em vez de mesclados.
    #[serde(default)]
    pub vault_id: Option<String>,
}

fn default_kind() -> String {
    "webdav".to_owned()
}
fn default_port() -> u16 {
    22
}
fn default_auth() -> String {
    "password".to_owned()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteProfileInput {
    pub id: Option<String>,
    pub name: String,
    pub url: String,
    pub username: String,
    #[serde(default)]
    pub allow_insecure_http: bool,
    #[serde(default)]
    pub remember_password: bool,
    /// Senha informada agora (necessária para guardar; ausente = manter a que já existe).
    pub password: Option<String>,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub path: String,
    #[serde(default = "default_auth")]
    pub auth_method: String,
    #[serde(default)]
    pub key_path: Option<String>,
    #[serde(default)]
    pub host_key: Option<String>,
}

impl RemoteProfileInput {
    /// Monta o perfil (validação de formato fica em [`storage_for`]).
    fn into_profile(self) -> RemoteProfile {
        let sftp = self.kind == "sftp";
        let username = self.username.trim().to_owned();
        let host = self.host.trim().to_owned();
        let path = self.path.trim().to_owned();
        let url = if sftp {
            format!("sftp://{username}@{host}:{}/{}", self.port, path.trim_start_matches('/'))
        } else {
            self.url.trim().to_owned()
        };
        RemoteProfile {
            id: self.id.unwrap_or_else(|| Uuid::new_v4().to_string()),
            name: self.name.trim().to_owned(),
            url,
            username,
            allow_insecure_http: self.allow_insecure_http,
            remember_password: self.remember_password,
            kind: self.kind,
            host,
            port: self.port,
            path,
            auth_method: self.auth_method,
            key_path: self.key_path.filter(|k| !k.trim().is_empty()),
            host_key: self.host_key.filter(|k| !k.trim().is_empty()),
            vault_id: None,
        }
    }
}

/// Cofre de segredos do SO (Secret Service no Linux, Keychain no macOS, Credential Manager no Windows).
mod secrets {
    const SERVICE: &str = "betterkeepass";

    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    fn entry(profile_id: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(SERVICE, &format!("webdav:{profile_id}")).map_err(|e| e.to_string())
    }

    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    pub fn store(profile_id: &str, password: &str) -> Result<(), String> {
        entry(profile_id)?.set_password(password).map_err(|e| {
            format!("não foi possível guardar a senha no cofre de segredos do sistema: {e}")
        })
    }

    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    pub fn load(profile_id: &str) -> Option<String> {
        entry(profile_id).ok()?.get_password().ok()
    }

    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    pub fn delete(profile_id: &str) {
        if let Ok(e) = entry(profile_id) {
            let _ = e.delete_credential();
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    pub fn store(_: &str, _: &str) -> Result<(), String> {
        Err("este sistema não tem cofre de segredos suportado".to_owned())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    pub fn load(_: &str) -> Option<String> {
        None
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    pub fn delete(_: &str) {}
}

fn profiles_path() -> Option<PathBuf> {
    session_data_dir().map(|d| d.join("remote_profiles.json"))
}

fn cache_dir() -> Option<PathBuf> {
    session_data_dir().map(|d| d.join("cache"))
}

fn load_profiles() -> Vec<RemoteProfile> {
    profiles_path()
        .and_then(|p| fs::read(p).ok())
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

fn save_profiles(profiles: &[RemoteProfile]) -> Result<(), String> {
    let path = profiles_path().ok_or("diretório de dados do usuário indisponível")?;
    let raw = serde_json::to_vec_pretty(profiles).map_err(|e| e.to_string())?;
    write_private_file(&path, &raw)
}

/// Cria o armazenamento do perfil. `secret` é a senha do servidor (ou a senha da chave SSH).
fn storage_for(profile: &RemoteProfile, secret: &str) -> Result<Box<dyn Storage>, String> {
    if profile.kind == "sftp" {
        let auth = if profile.auth_method == "key" {
            let path = profile.key_path.as_deref().ok_or("informe o arquivo da chave privada")?;
            let pem = fs::read_to_string(path).map_err(|e| format!("não foi possível ler a chave privada: {e}"))?;
            SftpAuth::Key {
                private_key: SecretString::from(pem),
                passphrase: (!secret.is_empty()).then(|| SecretString::from(secret.to_owned())),
            }
        } else {
            SftpAuth::Password(SecretString::from(secret.to_owned()))
        };
        let sftp = Sftp::new(SftpConfig {
            host: profile.host.clone(),
            port: profile.port,
            username: profile.username.clone(),
            auth,
            path: profile.path.clone(),
            host_key: profile.host_key.clone(),
        })
        .map_err(|e| e.to_string())?;
        return Ok(Box::new(sftp));
    }
    let dav = WebDav::new(&WebDavConfig {
        url: profile.url.clone(),
        username: profile.username.clone(),
        password: SecretString::from(secret.to_owned()),
        allow_insecure_http: profile.allow_insecure_http,
    })
    .map_err(|e| e.to_string())?;
    Ok(Box::new(dav))
}

/// O segredo é obrigatório, exceto para chave SSH sem senha.
fn secret_optional(profile: &RemoteProfile) -> bool {
    profile.kind == "sftp" && profile.auth_method == "key"
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteProfileDto {
    #[serde(flatten)]
    profile: RemoteProfile,
    /// Há senha guardada no sistema (não precisa digitar ao abrir).
    has_stored_password: bool,
}

#[tauri::command(async)]
pub(crate) fn list_remote_profiles() -> Vec<RemoteProfileDto> {
    load_profiles()
        .into_iter()
        .map(|profile| {
            let has_stored_password = profile.remember_password && secrets::load(&profile.id).is_some();
            RemoteProfileDto { profile, has_stored_password }
        })
        .collect()
}

#[tauri::command(async)]
pub(crate) fn save_remote_profile(input: RemoteProfileInput) -> Result<RemoteProfile, String> {
    let password = input.password.clone();
    let profile = input.into_profile();
    if profile.name.is_empty() {
        return Err("informe um nome para o servidor".to_owned());
    }
    if profile.kind == "sftp" && profile.host_key.is_none() {
        return Err("confie na chave do servidor antes de salvar".to_owned());
    }
    // Valida a configuração (URL https, caminho, chave) antes de salvar qualquer coisa.
    storage_for(&profile, "")?;

    if profile.remember_password {
        if let Some(pw) = password.as_deref().filter(|p| !p.is_empty()) {
            secrets::store(&profile.id, pw)?;
        } else if secrets::load(&profile.id).is_none() && !secret_optional(&profile) {
            return Err("informe a senha do servidor para guardá-la".to_owned());
        }
    } else {
        secrets::delete(&profile.id);
    }

    let mut profile = profile;
    let mut profiles = load_profiles();
    match profiles.iter_mut().find(|p| p.id == profile.id) {
        Some(existing) => {
            // Mesmo destino: continua exigindo o mesmo cofre. Destino novo: aprende de novo.
            let same_target = existing.kind == profile.kind
                && existing.url == profile.url
                && existing.host == profile.host
                && existing.port == profile.port
                && existing.path == profile.path;
            if same_target {
                profile.vault_id.clone_from(&existing.vault_id);
            }
            *existing = profile.clone();
        }
        None => profiles.push(profile.clone()),
    }
    save_profiles(&profiles)?;
    Ok(profile)
}

#[tauri::command(async)]
pub(crate) fn delete_remote_profile(id: String) -> Result<(), String> {
    let mut profiles = load_profiles();
    profiles.retain(|p| p.id != id);
    save_profiles(&profiles)?;
    secrets::delete(&id);
    if let Some(dir) = cache_dir() {
        OfflineCache::new(dir, &id).clear();
    }
    Ok(())
}

/// Passa a aceitar outro cofre neste servidor (esquece o id guardado; o próximo `open` aprende o novo).
#[tauri::command(async)]
pub(crate) fn reset_remote_vault_id(profile_id: String) -> Result<(), String> {
    let mut profiles = load_profiles();
    let p = profiles.iter_mut().find(|p| p.id == profile_id).ok_or("servidor não encontrado")?;
    p.vault_id = None;
    save_profiles(&profiles)
}

/// Obtém a impressão digital do servidor SSH para o usuário conferir e confiar nela.
#[tauri::command]
pub(crate) async fn fetch_sftp_host_key(host: String, port: u16) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || fetch_host_key(host.trim(), port).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

/// Testa a configuração e as credenciais sem salvar nada.
#[tauri::command]
pub(crate) async fn test_remote_connection(input: RemoteProfileInput) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let secret = input.password.clone().unwrap_or_default();
        let profile = input.into_profile();
        if profile.kind == "sftp" && profile.host_key.is_none() {
            return Err("confie na chave do servidor antes de testar".to_owned());
        }
        let storage = storage_for(&profile, &secret)?;
        match storage.revision().map_err(|e| e.to_string())? {
            Some(_) => Ok(()),
            None => Err("o servidor respondeu, mas o arquivo não existe nesse caminho".to_owned()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OpenRemoteResult {
    /// Aberto a partir da cópia local porque o servidor não respondeu.
    offline: bool,
}

#[tauri::command]
pub(crate) async fn open_remote_vault(
    state: State<'_, AppState>,
    profile_id: String,
    backend_password: Option<String>,
    password: String,
    keyfile: Option<String>,
    keep_open: Option<bool>,
) -> Result<OpenRemoteResult, String> {
    let profile = load_profiles()
        .into_iter()
        .find(|p| p.id == profile_id)
        .ok_or("servidor não encontrado")?;
    let server_password = match backend_password.filter(|p| !p.is_empty()).or_else(|| secrets::load(&profile.id)) {
        Some(p) => p,
        None if secret_optional(&profile) => String::new(),
        None => return Err("informe a senha do servidor".to_owned()),
    };

    let kf = keyfile.map(PathBuf::from);
    let secret = (!password.is_empty()).then(|| SecretString::from(password));
    let cache = OfflineCache::new(cache_dir().ok_or("diretório de dados do usuário indisponível")?, &profile.id);
    let url_path = PathBuf::from(&profile.url);

    let (vault, engine, source) = {
        let kf = kf.clone();
        let secret = secret.clone();
        let profile = profile.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let keyfile_bytes = kf.as_ref().map(fs::read).transpose().map_err(|e| e.to_string())?;
            let creds = Credentials { password: secret, keyfile: keyfile_bytes };
            let storage = storage_for(&profile, &server_password)?;
            let (vault, mut engine, source) =
                SyncEngine::open_cached(storage, &creds, cache).map_err(|e| e.to_string())?;
            // Recusa um arquivo de outro cofre; no primeiro uso, guarda o id no perfil.
            engine.expect_vault(&vault, profile.vault_id.as_deref()).map_err(|e| e.to_string())?;
            if profile.vault_id.is_none() {
                let mut profiles = load_profiles();
                if let Some(p) = profiles.iter_mut().find(|p| p.id == profile.id) {
                    p.vault_id = Some(vault.vault_id());
                    let _ = save_profiles(&profiles);
                }
            }
            let backups = session_data_dir().unwrap_or_else(std::env::temp_dir).join("backups").join(&profile.id);
            Ok::<_, String>((vault, engine.with_backups(backups, 10).with_device(crate::devices::identity()), source))
        })
        .await
        .map_err(|e| e.to_string())??
    };

    let mut guard = state.session.lock().map_err(|_| "falha ao armazenar cofre".to_owned())?;
    let mut unlocked = UnlockedVault::new(vault, url_path, secret, kf, keep_open.unwrap_or(false), engine);
    unlocked.remote_profile = Some(profile.id);
    *guard = Some(unlocked);
    Ok(OpenRemoteResult { offline: source == OpenSource::Cache })
}
