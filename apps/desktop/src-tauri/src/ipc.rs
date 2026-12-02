//! Servidor IPC local usado pelo `bkp-proxy` (extensão de navegador).
//!
//! Escuta em um socket Unix (`$XDG_RUNTIME_DIR/betterkeepass.sock`, modo `0600`), executa o
//! handshake Noise `XX` como respondedor e atende uma requisição cifrada por conexão.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use bkp_core::{NewEntry, Vault};
use bkp_protocol::{
    ClientRequest, ErrorCode, HostResponse, LoginCandidate, NoiseSession, read_frame, write_frame,
};
use secrecy::{ExposeSecret, SecretString};

use crate::UnlockedVault;

type SharedSession = Arc<Mutex<Option<UnlockedVault>>>;

const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// Caminho do socket, idêntico ao resolvido pelo `bkp-proxy`.
fn socket_path() -> PathBuf {
    if let Ok(p) = std::env::var("BKP_SOCKET_PATH")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p);
    }
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR")
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir).join("betterkeepass.sock");
    }
    std::env::temp_dir().join("betterkeepass.sock")
}

/// Inicia o servidor em uma thread dedicada. Falhas são registradas em `stderr` sem derrubar o app.
#[cfg(unix)]
pub fn spawn(session: SharedSession) {
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};

    let path = socket_path();
    std::thread::spawn(move || {
        // Remove socket órfão de execução anterior; se outra instância responde, não sobrescreve.
        if path.exists() {
            if std::os::unix::net::UnixStream::connect(&path).is_ok() {
                eprintln!("bkp-ipc: outra instância já escuta em {}", path.display());
                return;
            }
            let _ = std::fs::remove_file(&path);
        }
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("bkp-ipc: falha ao criar {}: {e}", path.display());
                return;
            }
        };
        if let Err(e) = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)) {
            eprintln!("bkp-ipc: falha ao restringir permissões do socket: {e}");
            return;
        }
        for conn in listener.incoming() {
            let Ok(stream) = conn else { continue };
            let session = Arc::clone(&session);
            std::thread::spawn(move || {
                if let Err(e) = handle_connection(stream, &session) {
                    eprintln!("bkp-ipc: conexão encerrada com erro: {e}");
                }
            });
        }
    });
}

#[cfg(not(unix))]
pub fn spawn(_session: SharedSession) {}

#[cfg(unix)]
fn handle_connection(
    mut stream: std::os::unix::net::UnixStream,
    session: &SharedSession,
) -> Result<(), String> {
    stream
        .set_read_timeout(Some(IO_TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(IO_TIMEOUT)))
        .map_err(|e| e.to_string())?;

    let mut noise = NoiseSession::new_responder().map_err(|e| e.to_string())?;
    let m1 = read_frame(&mut stream).map_err(|e| e.to_string())?;
    noise.read_handshake(&m1).map_err(|e| e.to_string())?;
    let m2 = noise.write_handshake(&[]).map_err(|e| e.to_string())?;
    write_frame(&mut stream, &m2).map_err(|e| e.to_string())?;
    let m3 = read_frame(&mut stream).map_err(|e| e.to_string())?;
    noise.read_handshake(&m3).map_err(|e| e.to_string())?;

    let cipher = read_frame(&mut stream).map_err(|e| e.to_string())?;
    let plain = noise.decrypt(&cipher).map_err(|e| e.to_string())?;

    let response = match serde_json::from_slice::<ClientRequest>(&plain) {
        Ok(req) => handle_request(req, session),
        Err(e) => error(ErrorCode::InvalidRequest, format!("requisição inválida: {e}")),
    };
    let body = serde_json::to_vec(&response).map_err(|e| e.to_string())?;
    let out = noise.encrypt(&body).map_err(|e| e.to_string())?;
    write_frame(&mut stream, &out).map_err(|e| e.to_string())
}

fn error(code: ErrorCode, message: impl Into<String>) -> HostResponse {
    HostResponse::Error {
        code,
        message: message.into(),
    }
}

fn handle_request(req: ClientRequest, session: &SharedSession) -> HostResponse {
    let Ok(mut guard) = session.lock() else {
        return error(ErrorCode::InternalError, "estado do cofre indisponível");
    };

    if matches!(req, ClientRequest::Ping) {
        return HostResponse::Pong {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            vault_unlocked: guard.is_some(),
        };
    }

    let Some(unlocked) = guard.as_mut() else {
        return error(ErrorCode::VaultLocked, "cofre bloqueado");
    };
    unlocked.last_activity = Instant::now();

    match req {
        ClientRequest::Ping => unreachable!("tratado acima"),
        ClientRequest::GetLogins { origin } => get_logins(&unlocked.vault, &origin),
        ClientRequest::GetTotp { entry_uuid } => match unlocked.vault.totp_now(entry_uuid) {
            Ok(otp) => HostResponse::Totp {
                code: otp.code,
                valid_for_secs: otp.valid_for_secs,
            },
            Err(e) => error(ErrorCode::InvalidRequest, e.to_string()),
        },
        ClientRequest::SaveLogin {
            origin,
            title,
            username,
            password,
        } => save_login(unlocked, &origin, title, username, password),
        ClientRequest::PairInit { .. } | ClientRequest::PairConfirm { .. } => error(
            ErrorCode::InvalidRequest,
            "pareamento ainda não implementado",
        ),
        ClientRequest::PasskeyCreate { .. } | ClientRequest::PasskeyGet { .. } => error(
            ErrorCode::InvalidRequest,
            "passkeys ainda não implementadas no aplicativo",
        ),
    }
}

/// Extrai o host de uma origem/URL (`https://a.b:8080/x` → `a.b`), em minúsculas.
fn host_of(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let rest = raw.split_once("://").map_or(raw, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if authority.starts_with('[') {
        authority.split(']').next()?.trim_start_matches('[')
    } else {
        authority.split(':').next()?
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// Igual, ou um é subdomínio do outro (`login.exemplo.com` ↔ `exemplo.com`).
fn hosts_match(a: &str, b: &str) -> bool {
    a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}"))
}

fn get_logins(vault: &Vault, origin: &str) -> HostResponse {
    let Some(origin_host) = host_of(origin) else {
        return error(ErrorCode::InvalidRequest, "origem inválida");
    };
    let summaries = match vault.list(None, true) {
        Ok(s) => s,
        Err(e) => return error(ErrorCode::InternalError, e.to_string()),
    };
    let mut candidates = Vec::new();
    for s in summaries
        .into_iter()
        .filter(|s| host_of(&s.url).is_some_and(|h| hosts_match(&h, &origin_host)))
    {
        let Ok(details) = vault.entry_details(s.uuid, true) else {
            continue;
        };
        let totp = if s.has_otp {
            vault.totp_now(s.uuid).ok().map(|o| o.code)
        } else {
            None
        };
        candidates.push(LoginCandidate {
            entry_uuid: s.uuid,
            title: s.title,
            username: s.username,
            password: details
                .password
                .map(|p| p.expose_secret().to_owned())
                .unwrap_or_default(),
            totp,
        });
    }
    HostResponse::Logins { candidates }
}

fn save_login(
    unlocked: &mut UnlockedVault,
    origin: &str,
    title: String,
    username: String,
    password: String,
) -> HostResponse {
    if host_of(origin).is_none() {
        return error(ErrorCode::InvalidRequest, "origem inválida");
    }
    let uuid = match unlocked.vault.add_entry(
        None,
        NewEntry {
            title,
            username: Some(username),
            password: Some(SecretString::from(password)),
            url: Some(origin.to_owned()),
            ..NewEntry::default()
        },
    ) {
        Ok(u) => u,
        Err(e) => return error(ErrorCode::InternalError, e.to_string()),
    };
    if let Err(e) = unlocked.vault.save(
        &unlocked.path,
        unlocked.master_password.clone(),
        unlocked.keyfile.as_deref(),
    ) {
        return error(ErrorCode::InternalError, e.to_string());
    }
    HostResponse::LoginSaved { entry_uuid: uuid }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_extraction() {
        assert_eq!(host_of("https://Login.Example.com:8443/a?b").as_deref(), Some("login.example.com"));
        assert_eq!(host_of("example.com/path").as_deref(), Some("example.com"));
        assert_eq!(host_of("https://u:p@example.com").as_deref(), Some("example.com"));
        assert_eq!(host_of(""), None);
    }

    #[test]
    fn host_matching() {
        assert!(hosts_match("example.com", "example.com"));
        assert!(hosts_match("login.example.com", "example.com"));
        assert!(!hosts_match("evilexample.com", "example.com"));
    }

    #[test]
    fn ping_when_locked() {
        let session: SharedSession = Arc::new(Mutex::new(None));
        match handle_request(ClientRequest::Ping, &session) {
            HostResponse::Pong { vault_unlocked, .. } => assert!(!vault_unlocked),
            other => panic!("inesperado: {other:?}"),
        }
        assert!(matches!(
            handle_request(ClientRequest::GetLogins { origin: "https://a.com".into() }, &session),
            HostResponse::Error { code: ErrorCode::VaultLocked, .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn noise_roundtrip_over_socket() {
        let (mut client, server) = std::os::unix::net::UnixStream::pair().unwrap();
        let session: SharedSession = Arc::new(Mutex::new(None));
        let t = std::thread::spawn(move || handle_connection(server, &session));

        let mut n = NoiseSession::new_initiator().unwrap();
        write_frame(&mut client, &n.write_handshake(&[]).unwrap()).unwrap();
        n.read_handshake(&read_frame(&mut client).unwrap()).unwrap();
        write_frame(&mut client, &n.write_handshake(&[]).unwrap()).unwrap();
        write_frame(&mut client, &n.encrypt(br#"{"type":"Ping"}"#).unwrap()).unwrap();
        let resp = n.decrypt(&read_frame(&mut client).unwrap()).unwrap();
        let parsed: HostResponse = serde_json::from_slice(&resp).unwrap();
        assert!(matches!(parsed, HostResponse::Pong { vault_unlocked: false, .. }));
        t.join().unwrap().unwrap();
    }
}
