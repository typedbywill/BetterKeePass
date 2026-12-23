//! Erros do `bkp-storage`.

use thiserror::Error;

/// Resultado padrão do crate.
pub type Result<T> = std::result::Result<T, StorageError>;

impl StorageError {
    /// `true` para falhas de rede/servidor em que vale trabalhar offline e tentar depois.
    #[must_use]
    pub fn is_unavailable(&self) -> bool {
        matches!(self, Self::Unavailable(_))
    }
}

/// Erros de armazenamento e sincronização.
#[derive(Debug, Error)]
pub enum StorageError {
    /// Erro de E/S.
    #[error("erro de E/S: {0}")]
    Io(#[from] std::io::Error),

    /// Erro do núcleo (abrir, salvar ou mesclar o cofre).
    #[error(transparent)]
    Core(#[from] bkp_core::CoreError),

    /// Falha de entropia ao criar arquivo temporário.
    #[error("falha ao obter entropia do sistema: {0}")]
    Random(#[from] getrandom::Error),

    /// O arquivo continuou mudando durante todas as tentativas de sincronização.
    #[error("o arquivo remoto continua sendo alterado; tente sincronizar novamente")]
    TooManyConflicts,

    /// Usuário ou senha recusados pelo servidor.
    #[error("credenciais recusadas pelo servidor")]
    Unauthorized,

    /// Servidor SSH ainda não confiado: o usuário precisa conferir a impressão digital e aceitá-la.
    #[error(
        "chave do servidor desconhecida ({fingerprint}); confira a impressão digital e confie nela"
    )]
    HostKeyUnknown {
        /// Impressão digital SHA-256 apresentada pelo servidor (`SHA256:...`).
        fingerprint: String,
    },

    /// A chave do servidor SSH mudou desde que foi confiada (possível ataque *man-in-the-middle*).
    #[error("a chave do servidor mudou (esperada {expected}, recebida {found}); conexão recusada")]
    HostKeyChanged {
        /// Impressão digital confiada anteriormente.
        expected: String,
        /// Impressão digital apresentada agora.
        found: String,
    },

    /// O arquivo do armazenamento (ou uma cópia conflitante) é de outro cofre: não foi mesclado.
    #[error(
        "este arquivo é outro cofre (esperado {expected}, encontrado {found}); nada foi mesclado"
    )]
    VaultMismatch {
        /// Identificador do cofre aberto neste dispositivo.
        expected: String,
        /// Identificador do cofre encontrado no armazenamento.
        found: String,
    },

    /// Configuração inválida (URL malformada, `http://` sem permissão etc.).
    #[error("configuração inválida: {0}")]
    InvalidConfig(String),

    /// Backend indisponível (rede, servidor, permissão).
    #[error("armazenamento indisponível: {0}")]
    Unavailable(String),
}
