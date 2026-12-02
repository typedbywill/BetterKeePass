//! Cofres em servidores WebDAV/Nextcloud: perfis, senha no cofre de segredos do SO e comandos.

use std::{fs, path::PathBuf};

use bkp_storage::{Credentials, OfflineCache, OpenSource, Storage, SyncEngine, WebDav, WebDavConfig};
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

fn webdav_for(profile: &RemoteProfile, password: &str) -> Result<WebDav, String> {
    WebDav::new(&WebDavConfig {
        url: profile.url.clone(),
        username: profile.username.clone(),
        password: SecretString::from(password.to_owned()),
        allow_insecure_http: profile.allow_insecure_http,
    })
    .map_err(|e| e.to_string())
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
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return Err("informe um nome para o servidor".to_owned());
    }
    let profile = RemoteProfile {
        id: input.id.clone().unwrap_or_else(|| Uuid::new_v4().to_string()),
        name,
        url: input.url.trim().to_owned(),
        username: input.username.trim().to_owned(),
        allow_insecure_http: input.allow_insecure_http,
        remember_password: input.remember_password,
    };
    // Valida a URL (https, aponta para arquivo) antes de salvar qualquer coisa.
    webdav_for(&profile, "")?;

    if profile.remember_password {
        if let Some(pw) = input.password.as_deref().filter(|p| !p.is_empty()) {
            secrets::store(&profile.id, pw)?;
        } else if secrets::load(&profile.id).is_none() {
            return Err("informe a senha do servidor para guardá-la".to_owned());
        }
    } else {
        secrets::delete(&profile.id);
    }

    let mut profiles = load_profiles();
    match profiles.iter_mut().find(|p| p.id == profile.id) {
        Some(existing) => *existing = profile.clone(),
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

/// Testa URL e credenciais sem salvar nada.
#[tauri::command]
pub(crate) async fn test_remote_connection(
    url: String,
    username: String,
    password: String,
    allow_insecure_http: Option<bool>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let profile = RemoteProfile {
            id: String::new(),
            name: String::new(),
            url,
            username,
            allow_insecure_http: allow_insecure_http.unwrap_or(false),
            remember_password: false,
        };
        let dav = webdav_for(&profile, &password)?;
        match dav.revision().map_err(|e| e.to_string())? {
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
    let server_password = backend_password
        .filter(|p| !p.is_empty())
        .or_else(|| secrets::load(&profile.id))
        .ok_or("informe a senha do servidor")?;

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
            let storage: Box<dyn Storage> = Box::new(webdav_for(&profile, &server_password)?);
            let (vault, engine, source) =
                SyncEngine::open_cached(storage, &creds, cache).map_err(|e| e.to_string())?;
            let backups = session_data_dir().unwrap_or_else(std::env::temp_dir).join("backups").join(&profile.id);
            Ok::<_, String>((vault, engine.with_backups(backups, 10), source))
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
