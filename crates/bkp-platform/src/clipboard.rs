//! Área de transferência segura com limpeza automática temporizada.

use std::{
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

#[cfg(target_os = "macos")]
use arboard::SetExtApple as _;
#[cfg(all(unix, not(target_os = "macos")))]
use arboard::SetExtLinux as _;
#[cfg(windows)]
use arboard::SetExtWindows as _;
use secrecy::{ExposeSecret, SecretString};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ClipboardError {
    #[error("erro ao acessar a área de transferência do sistema: {0}")]
    Backend(String),
}

/// Estado compartilhado: a instância do `arboard::Clipboard` precisa viver enquanto o
/// conteúdo deve permanecer disponível (em X11/Wayland o processo é o "dono" da seleção;
/// descartar a instância faz o conteúdo copiado desaparecer).
#[derive(Default)]
struct Inner {
    clipboard: Option<arboard::Clipboard>,
    last_secret: Option<String>,
    generation: u64,
}

/// Gerenciador de área de transferência que limpa segredos automaticamente após N segundos.
#[derive(Default)]
pub struct ClipboardManager {
    inner: Arc<Mutex<Inner>>,
}

impl ClipboardManager {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Copia `secret` para a área de transferência e agenda limpeza após `clear_after_secs`.
    pub fn copy_secret(
        &self,
        secret: &SecretString,
        clear_after_secs: u64,
    ) -> Result<(), ClipboardError> {
        let value = secret.expose_secret().to_owned();
        let generation = {
            let mut g = self
                .inner
                .lock()
                .map_err(|_| ClipboardError::Backend("estado corrompido".to_owned()))?;
            if g.clipboard.is_none() {
                g.clipboard = Some(
                    arboard::Clipboard::new()
                        .map_err(|e| ClipboardError::Backend(e.to_string()))?,
                );
            }
            let cb = g.clipboard.as_mut().expect("inicializado acima");
            // Marca como sensível para que gerenciadores de histórico (cliphist, Klipper,
            // histórico do Windows etc.) não gravem o segredo.
            if let Err(e) = cb.set().exclude_from_history().text(value.clone()) {
                // Instância possivelmente inválida: descarta para recriar na próxima vez.
                g.clipboard = None;
                return Err(ClipboardError::Backend(e.to_string()));
            }
            g.last_secret = Some(value.clone());
            g.generation += 1;
            g.generation
        };

        if clear_after_secs > 0 {
            let inner = Arc::clone(&self.inner);
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(clear_after_secs));
                let Ok(mut g) = inner.lock() else { return };
                // Só limpa se nenhuma cópia mais recente aconteceu.
                if g.generation != generation {
                    return;
                }
                if let Some(cb) = g.clipboard.as_mut()
                    && cb.get_text().ok().as_deref() == Some(value.as_str())
                {
                    let _ = cb.clear();
                }
                g.last_secret = None;
            });
        }

        Ok(())
    }
}
