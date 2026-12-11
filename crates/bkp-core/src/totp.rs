//! Cálculo de códigos TOTP (RFC 6238) a partir de entradas `.kdbx` e URIs `otpauth://`.

use std::time::{SystemTime, UNIX_EPOCH};

use keepass::db::{Entry, TOTP};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{CoreError, Result};

/// Converte uma chave Base32 ou URI de configuração em um campo `otp` protegido.
pub fn normalize_totp_setup(input: &str) -> Result<SecretString> {
    let invalid = || CoreError::InvalidInput("configuração TOTP inválida".to_owned());
    let input = input.trim();
    let uri = if let Some((scheme, rest)) = input.split_once("://") {
        let (kind, label_and_query) = rest.split_once('/').ok_or_else(invalid)?;
        let (label, query) = label_and_query
            .split('#')
            .next()
            .and_then(|part| part.split_once('?'))
            .ok_or_else(invalid)?;
        if !scheme.eq_ignore_ascii_case("otpauth") || !kind.eq_ignore_ascii_case("totp") {
            return Err(invalid());
        }
        // KeePass usa oito dígitos por padrão. URIs otpauth usam seis quando omitidos.
        format!("otpauth://totp/{label}?digits=6&{query}")
    } else {
        let key = Zeroizing::new(
            input
                .chars()
                .filter(|c| !c.is_whitespace())
                .map(|c| c.to_ascii_uppercase())
                .collect::<String>(),
        );
        if !key.trim_end_matches('=').bytes().all(|b| matches!(b, b'A'..=b'Z' | b'2'..=b'7')) {
            return Err(invalid());
        }
        format!("otpauth://totp/BetterKeePass?digits=6&secret={}", key.as_str())
    };
    let uri = SecretString::from(uri);
    use secrecy::ExposeSecret as _;
    let otp: TOTP = uri.expose_secret().parse().map_err(|_| invalid())?;
    validate_otp(&otp)?;
    if Zeroizing::new(otp.get_secret()).is_empty() {
        return Err(invalid());
    }
    Ok(uri)
}

fn validate_otp(otp: &TOTP) -> Result<()> {
    if otp.period == 0 || !(1..=10).contains(&otp.digits) {
        return Err(CoreError::InvalidInput("configuração TOTP inválida".to_owned()));
    }
    Ok(())
}

/// Código TOTP gerado com sua janela de validade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtpCode {
    /// Código numérico formatado (com zeros à esquerda).
    pub code: String,
    /// Segundos restantes de validade no intervalo atual.
    pub valid_for_secs: u64,
    /// Período configurado em segundos.
    pub period_secs: u64,
}

/// Gera o código TOTP atual para uma entrada que possua o campo `otp`.
pub fn totp_from_entry(entry: &Entry) -> Result<OtpCode> {
    let otp = entry.get_otp()?;
    validate_otp(&otp)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| {
            CoreError::InvalidInput("relógio do sistema anterior à época Unix".to_owned())
        })?
        .as_secs();
    Ok(from_keepass_otp(&otp, now))
}

/// Gera um código TOTP a partir de uma URI `otpauth://` em um instante Unix específico.
pub fn totp_from_uri_at(uri: &str, unix_secs: u64) -> Result<OtpCode> {
    let otp: TOTP = uri.parse()?;
    validate_otp(&otp)?;
    Ok(from_keepass_otp(&otp, unix_secs))
}

fn from_keepass_otp(otp: &TOTP, unix_secs: u64) -> OtpCode {
    let generated = otp.value_at(unix_secs);
    OtpCode {
        code: generated.code,
        valid_for_secs: generated.valid_for.as_secs(),
        period_secs: generated.period.as_secs(),
    }
}
