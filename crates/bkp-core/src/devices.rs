//! Registro de dispositivos dentro do próprio cofre.
//!
//! Cada instalação grava um item em `Meta.CustomData` (`BetterKeePass.Device.<id>`) com nome,
//! plataforma, versão e a hora do último sync. O item viaja criptografado junto com o `.kdbx` e o
//! KeePassXC o preserva, então qualquer dispositivo sabe quem mais usa o cofre e se está em dia.
//!
//! O crate `keepass` não mescla o `CustomData` do `Meta`; a união é feita aqui, por chave, vencendo
//! o `last_modification_time` mais novo. Esquecer um dispositivo grava uma lápide para o merge não
//! ressuscitá-lo.

use std::collections::HashMap;

use chrono::{NaiveDateTime, Utc};
use keepass::db::{CustomDataItem, CustomDataValue};
use serde::{Deserialize, Serialize};

use crate::{
    error::{CoreError, Result},
    vault::Vault,
};

const KEY_PREFIX: &str = "BetterKeePass.Device.";

/// Dispositivo que usa o cofre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    /// Identificador estável da instalação (UUID).
    pub id: String,
    /// Nome exibido (ex.: "Notebook do trabalho").
    pub name: String,
    /// `linux`, `windows`, `macos`, `android`, `cli`…
    pub platform: String,
    /// Versão do app que gravou o registro.
    pub app_version: String,
    /// Último ciclo de sync concluído, em segundos desde a época Unix.
    pub last_sync_at: i64,
}

/// Formato gravado no cofre (sem o `id`, que está na chave).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    #[serde(default)]
    name: String,
    #[serde(default)]
    platform: String,
    #[serde(default)]
    app_version: String,
    #[serde(default)]
    last_sync_at: i64,
    /// Lápide: o dispositivo foi esquecido.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    removed: bool,
}

fn now() -> NaiveDateTime {
    // KDBX guarda segundos; truncar evita comparar frações que não sobrevivem ao salvar.
    let secs = Utc::now().timestamp();
    chrono::DateTime::from_timestamp(secs, 0)
        .map_or_else(|| Utc::now().naive_utc(), |d| d.naive_utc())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn key_for(id: &str) -> String {
    format!("{KEY_PREFIX}{id}")
}

fn parse(item: &CustomDataItem) -> Option<Stored> {
    match item.value.as_ref()? {
        CustomDataValue::String(s) => serde_json::from_str(s).ok(),
        CustomDataValue::Binary(_) => None,
    }
}

fn encode(stored: &Stored, at: NaiveDateTime) -> Result<CustomDataItem> {
    Ok(CustomDataItem {
        value: Some(CustomDataValue::String(serde_json::to_string(stored)?)),
        last_modification_time: Some(at),
    })
}

impl Vault {
    /// Identificador da linhagem do cofre (UUID do grupo raiz): dois arquivos com o mesmo valor
    /// são cópias do mesmo cofre.
    #[must_use]
    pub fn vault_id(&self) -> String {
        self.db.root().id().uuid().to_string()
    }

    /// Registra (ou atualiza) este dispositivo. `last_sync_at` vira "agora".
    pub fn register_device(
        &mut self,
        id: &str,
        name: &str,
        platform: &str,
        app_version: &str,
    ) -> Result<()> {
        if !valid_id(id) {
            return Err(CoreError::InvalidInput(format!(
                "id de dispositivo inválido: {id}"
            )));
        }
        let at = now();
        let stored = Stored {
            name: name.trim().to_owned(),
            platform: platform.to_owned(),
            app_version: app_version.to_owned(),
            last_sync_at: at.and_utc().timestamp(),
            removed: false,
        };
        self.db
            .meta
            .custom_data
            .insert(key_for(id), encode(&stored, at)?);
        Ok(())
    }

    /// Hora (Unix, segundos) do último registro deste dispositivo, se existir e não for lápide.
    #[must_use]
    pub fn device_last_sync(&self, id: &str) -> Option<i64> {
        let stored = parse(self.db.meta.custom_data.get(&key_for(id))?)?;
        (!stored.removed).then_some(stored.last_sync_at)
    }

    /// Dispositivos ativos, do mais recente para o mais antigo.
    #[must_use]
    pub fn list_devices(&self) -> Vec<DeviceInfo> {
        let mut out: Vec<DeviceInfo> = self
            .db
            .meta
            .custom_data
            .iter()
            .filter_map(|(key, item)| {
                let id = key.strip_prefix(KEY_PREFIX)?;
                let s = parse(item)?;
                (!s.removed).then(|| DeviceInfo {
                    id: id.to_owned(),
                    name: s.name,
                    platform: s.platform,
                    app_version: s.app_version,
                    last_sync_at: s.last_sync_at,
                })
            })
            .collect();
        out.sort_by(|a, b| {
            b.last_sync_at
                .cmp(&a.last_sync_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    /// Tira um dispositivo da lista (lápide). Não revoga acesso: para isso, troque a senha mestra.
    pub fn forget_device(&mut self, id: &str) -> Result<()> {
        if !valid_id(id) {
            return Err(CoreError::InvalidInput(format!(
                "id de dispositivo inválido: {id}"
            )));
        }
        let stored = Stored {
            name: String::new(),
            platform: String::new(),
            app_version: String::new(),
            last_sync_at: 0,
            removed: true,
        };
        self.db
            .meta
            .custom_data
            .insert(key_for(id), encode(&stored, now())?);
        Ok(())
    }

    /// União por chave do registro de dispositivos; vence o `last_modification_time` mais novo.
    pub(crate) fn merge_device_registry(&mut self, other: &Self) {
        let incoming: HashMap<&String, &CustomDataItem> = other
            .db
            .meta
            .custom_data
            .iter()
            .filter(|(k, _)| k.starts_with(KEY_PREFIX))
            .collect();
        for (key, item) in incoming {
            let newer = match self.db.meta.custom_data.get(key) {
                None => true,
                Some(local) => match (local.last_modification_time, item.last_modification_time) {
                    (Some(l), Some(r)) => r > l,
                    (None, Some(_)) => true,
                    _ => false,
                },
            };
            if newer {
                self.db.meta.custom_data.insert(key.clone(), item.clone());
            }
        }
    }
}
