//! Identidade deste dispositivo e comandos do painel de sincronização (estado, dispositivos).

use std::fs;

use bkp_storage::{DeviceIdentity, SyncStatus};
use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use crate::{AppState, session_data_dir, write_private_file};

#[derive(Serialize, Deserialize)]
struct DeviceFile {
    id: String,
    name: String,
}

fn device_path() -> Option<std::path::PathBuf> {
    session_data_dir().map(|d| d.join("device.json"))
}

fn default_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| fs::read_to_string("/etc/hostname").ok())
        .map(|h| h.trim().to_owned())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "Desktop".to_owned())
}

/// Lê (ou cria na primeira vez) o identificador estável desta instalação.
fn load_or_create() -> DeviceFile {
    if let Some(file) = device_path()
        .and_then(|p| fs::read(p).ok())
        .and_then(|raw| serde_json::from_slice::<DeviceFile>(&raw).ok())
        .filter(|f| !f.id.is_empty())
    {
        return file;
    }
    let file = DeviceFile { id: Uuid::new_v4().to_string(), name: default_name() };
    // Sem diretório de dados o id vale só nesta execução (o registro no cofre se acumularia).
    let _ = save(&file);
    file
}

fn save(file: &DeviceFile) -> Result<(), String> {
    let path = device_path().ok_or("diretório de dados do usuário indisponível")?;
    write_private_file(&path, &serde_json::to_vec_pretty(file).map_err(|e| e.to_string())?)
}

/// Identidade usada no registro de dispositivos do cofre.
pub(crate) fn identity() -> DeviceIdentity {
    let file = load_or_create();
    DeviceIdentity {
        id: file.id,
        name: file.name,
        platform: std::env::consts::OS.to_owned(),
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeviceDto {
    id: String,
    name: String,
    platform: String,
    app_version: String,
    last_sync_at: i64,
    this_device: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SyncOverview {
    vault_id: String,
    /// O cofre vem de um servidor (WebDAV/SFTP), e não de um arquivo local.
    remote: bool,
    this_device_id: String,
    this_device_name: String,
    last_success_at: Option<i64>,
    pending: bool,
    last_error: Option<String>,
    /// `upToDate`, `pulled`, `pushed` ou `offline` (ausente antes do primeiro ciclo).
    last_status: Option<&'static str>,
    devices: Vec<DeviceDto>,
}

/// Estado do sync e dispositivos que usam o cofre aberto.
#[tauri::command]
pub(crate) fn get_sync_overview(state: State<'_, AppState>) -> Result<SyncOverview, String> {
    let guard = state.session.lock().map_err(|_| "sessão indisponível".to_owned())?;
    let unlocked = guard.as_ref().ok_or("cofre bloqueado")?;
    let me = identity();
    let s = unlocked.engine.state();
    let devices = unlocked
        .vault
        .list_devices()
        .into_iter()
        .map(|d| DeviceDto {
            this_device: d.id == me.id,
            id: d.id,
            name: d.name,
            platform: d.platform,
            app_version: d.app_version,
            last_sync_at: d.last_sync_at,
        })
        .collect();
    Ok(SyncOverview {
        vault_id: unlocked.vault.vault_id(),
        remote: unlocked.remote_profile.is_some(),
        this_device_id: me.id,
        this_device_name: me.name,
        last_success_at: s.last_success_at,
        pending: s.pending,
        last_error: s.last_error,
        last_status: s.last_status.map(|st| match st {
            SyncStatus::UpToDate => "upToDate",
            SyncStatus::Pulled => "pulled",
            SyncStatus::Pushed => "pushed",
            SyncStatus::Offline => "offline",
        }),
        devices,
    })
}

/// Renomeia este dispositivo; o novo nome vai para o cofre no próximo sync.
#[tauri::command]
pub(crate) fn set_device_name(state: State<'_, AppState>, name: String) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 60 {
        return Err("o nome deve ter de 1 a 60 caracteres".to_owned());
    }
    let mut file = load_or_create();
    name.clone_into(&mut file.name);
    save(&file)?;
    let mut guard = state.session.lock().map_err(|_| "sessão indisponível".to_owned())?;
    if let Some(unlocked) = guard.as_mut() {
        unlocked.engine.set_device(identity());
        unlocked.dirty = true;
    }
    Ok(())
}

/// Tira um dispositivo da lista e grava no arquivo. Não revoga acesso (troque a senha mestra).
#[tauri::command(async)]
pub(crate) fn forget_device(state: State<'_, AppState>, device_id: String) -> Result<(), String> {
    let mut guard = state.session.lock().map_err(|_| "sessão indisponível".to_owned())?;
    let unlocked = guard.as_mut().ok_or("cofre bloqueado")?;
    if device_id == identity().id {
        return Err("este é o dispositivo atual".to_owned());
    }
    unlocked.vault.forget_device(&device_id).map_err(|e| e.to_string())?;
    unlocked.persist().map(|_| ())
}
