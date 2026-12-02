//! Servidor IPC local usado pelo `bkp-proxy` (extensão de navegador).
//!
//! Escuta em um socket Unix (`$XDG_RUNTIME_DIR/betterkeepass.sock`, modo `0600`), executa o
//! handshake Noise `XX` como respondedor e atende uma requisição cifrada por conexão.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use base64::Engine as _;
use bkp_core::{NewEntry, Vault};
use bkp_protocol::{
    ClientRequest, ErrorCode, HostResponse, LoginCandidate, NoiseSession, PairedBrowser,
    PairingChallenge, read_frame, write_frame,
};
use bkp_passkey::{CreateCredentialRequest, GetAssertionRequest};
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use uuid::Uuid;

use crate::UnlockedVault;

pub(crate) type SharedSession = Arc<Mutex<Option<UnlockedVault>>>;

const IO_TIMEOUT: Duration = Duration::from_secs(10);
const PAIRING_TTL: Duration = Duration::from_secs(300);
const MAX_CODE_ATTEMPTS: u8 = 3;

/// Pedido de pareamento aguardando o código digitado na extensão.
pub(crate) struct PendingPairing {
    browser_id: Uuid,
    name: String,
    key_b64: String,
    code: String,
    attempts: u8,
    created: Instant,
}

/// Visão do pedido pendente exibida pela UI do desktop.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PendingPairingView {
    pub browser_id: Uuid,
    pub browser_name: String,
    pub code: String,
}

impl PendingPairing {
    pub(crate) fn view(&self) -> PendingPairingView {
        PendingPairingView {
            browser_id: self.browser_id,
            browser_name: self.name.clone(),
            code: self.code.clone(),
        }
    }
    fn expired(&self) -> bool {
        self.created.elapsed() > PAIRING_TTL
    }
}

pub(crate) type SharedPending = Arc<Mutex<Option<PendingPairing>>>;
pub(crate) type SharedPaired = Arc<Mutex<Vec<PairedBrowser>>>;
type Notifier = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;
type Persister = Arc<dyn Fn(&[PairedBrowser]) + Send + Sync>;

/// Estado compartilhado entre o servidor IPC e o restante do aplicativo.
#[derive(Clone)]
pub(crate) struct IpcContext {
    pub session: SharedSession,
    pub paired: SharedPaired,
    pub pending: SharedPending,
    pub notify: Notifier,
    pub persist: Persister,
}

/// Contexto do chamador autenticado pelo handshake Noise.
struct Caller {
    key_b64: String,
}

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
pub(crate) fn spawn(ctx: IpcContext) {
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
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                if let Err(e) = handle_connection(stream, &ctx) {
                    eprintln!("bkp-ipc: conexão encerrada com erro: {e}");
                }
            });
        }
    });
}

#[cfg(not(unix))]
pub(crate) fn spawn(_ctx: IpcContext) {}

#[cfg(unix)]
fn handle_connection(
    mut stream: std::os::unix::net::UnixStream,
    ctx: &IpcContext,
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
    let remote = noise
        .remote_static_public_key()
        .ok_or_else(|| "chave estática remota ausente".to_owned())?;
    let caller = Caller {
        key_b64: base64::engine::general_purpose::STANDARD.encode(remote),
    };

    let cipher = read_frame(&mut stream).map_err(|e| e.to_string())?;
    let plain = noise.decrypt(&cipher).map_err(|e| e.to_string())?;

    let response = match serde_json::from_slice::<ClientRequest>(&plain) {
        Ok(req) => handle_request(req, ctx, &caller),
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

fn handle_request(req: ClientRequest, ctx: &IpcContext, caller: &Caller) -> HostResponse {
    let is_paired = ctx
        .paired
        .lock()
        .is_ok_and(|p| p.iter().any(|b| b.public_key_b64 == caller.key_b64));

    match req {
        ClientRequest::Ping => {
            let unlocked = ctx.session.lock().is_ok_and(|g| g.is_some());
            return HostResponse::Pong {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                vault_unlocked: unlocked,
                paired: is_paired,
            };
        }
        ClientRequest::PairInit { browser_name, .. } => {
            return pair_init(ctx, caller, &browser_name);
        }
        ClientRequest::PairConfirm {
            browser_id,
            confirmation_code,
        } => return pair_confirm(ctx, caller, browser_id, &confirmation_code),
        _ => {}
    }

    if !is_paired {
        return error(
            ErrorCode::PairingRequired,
            "navegador não pareado: pareie pela extensão",
        );
    }

    let Ok(mut guard) = ctx.session.lock() else {
        return error(ErrorCode::InternalError, "estado do cofre indisponível");
    };
    let Some(unlocked) = guard.as_mut() else {
        return error(ErrorCode::VaultLocked, "cofre bloqueado");
    };
    unlocked.last_activity = Instant::now();

    match req {
        ClientRequest::GetLogins { origin } => get_logins(&unlocked.vault, &origin),
        ClientRequest::GetCredential { entry_uuid, origin } => {
            get_credential(&unlocked.vault, entry_uuid, &origin)
        }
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
        ClientRequest::PasskeyCreate { request } => passkey_create(unlocked, &request),
        ClientRequest::PasskeyGet {
            request,
            allow_credential_ids,
        } => passkey_get(unlocked, &request, &allow_credential_ids),
        ClientRequest::Ping | ClientRequest::PairInit { .. } | ClientRequest::PairConfirm { .. } => {
            error(ErrorCode::InternalError, "rota inesperada")
        }
    }
}

fn pair_init(ctx: &IpcContext, caller: &Caller, browser_name: &str) -> HostResponse {
    let mut raw = [0u8; 4];
    if getrandom::fill(&mut raw).is_err() {
        return error(ErrorCode::InternalError, "falha ao gerar código");
    }
    let code = format!("{:06}", u32::from_be_bytes(raw) % 1_000_000);
    let name = browser_name.trim();
    let name = if name.is_empty() { "Navegador" } else { name };
    let pending = PendingPairing {
        browser_id: Uuid::new_v4(),
        name: name.chars().take(64).collect(),
        key_b64: caller.key_b64.clone(),
        code,
        attempts: 0,
        created: Instant::now(),
    };
    let view = pending.view();
    let challenge = PairingChallenge {
        browser_id: pending.browser_id,
        // O código só aparece no desktop; nunca volta pelo canal da extensão.
        confirmation_code: String::new(),
    };
    match ctx.pending.lock() {
        Ok(mut slot) => *slot = Some(pending),
        Err(_) => return error(ErrorCode::InternalError, "estado de pareamento indisponível"),
    }
    (ctx.notify)(
        "pairing-requested",
        serde_json::to_value(&view).unwrap_or_default(),
    );
    HostResponse::PairChallenge { challenge }
}

fn pair_confirm(ctx: &IpcContext, caller: &Caller, id: Uuid, code: &str) -> HostResponse {
    let Ok(mut slot) = ctx.pending.lock() else {
        return error(ErrorCode::InternalError, "estado de pareamento indisponível");
    };
    let Some(p) = slot.as_mut() else {
        return error(ErrorCode::InvalidRequest, "nenhum pareamento pendente");
    };
    if p.browser_id != id || p.key_b64 != caller.key_b64 {
        return error(ErrorCode::InvalidRequest, "pareamento não corresponde a este navegador");
    }
    if p.expired() {
        *slot = None;
        (ctx.notify)("pairing-finished", serde_json::Value::Null);
        return error(ErrorCode::InvalidRequest, "pedido de pareamento expirou");
    }
    if p.code != code.trim() {
        p.attempts += 1;
        if p.attempts >= MAX_CODE_ATTEMPTS {
            *slot = None;
            (ctx.notify)("pairing-finished", serde_json::Value::Null);
            return error(ErrorCode::InvalidRequest, "muitas tentativas; inicie o pareamento de novo");
        }
        return error(ErrorCode::InvalidRequest, "código incorreto");
    }
    let Some(done) = slot.take() else {
        return error(ErrorCode::InternalError, "estado inconsistente");
    };
    drop(slot);
    let browser = PairedBrowser {
        id: done.browser_id,
        name: done.name,
        public_key_b64: done.key_b64,
        paired_at: now_iso8601(),
    };
    if let Ok(mut list) = ctx.paired.lock() {
        // Uma chave = um navegador: repareamento substitui o registro anterior.
        list.retain(|b| b.public_key_b64 != browser.public_key_b64);
        list.push(browser.clone());
        (ctx.persist)(&list);
    }
    (ctx.notify)("pairing-finished", serde_json::Value::Null);
    HostResponse::Paired { browser }
}

/// Data/hora UTC em ISO-8601 (`2026-12-02T10:00:00Z`) sem depender de crates de calendário.
fn now_iso8601() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // Algoritmo de Howard Hinnant (civil_from_days).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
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

fn matching_summaries(vault: &Vault, origin: &str) -> Result<Vec<bkp_core::EntrySummary>, HostResponse> {
    let Some(origin_host) = host_of(origin) else {
        return Err(error(ErrorCode::InvalidRequest, "origem inválida"));
    };
    let summaries = vault
        .list(None, true)
        .map_err(|e| error(ErrorCode::InternalError, e.to_string()))?;
    Ok(summaries
        .into_iter()
        .filter(|s| host_of(&s.url).is_some_and(|h| hosts_match(&h, &origin_host)))
        .collect())
}

/// Lista candidatos **sem** senha/TOTP; o segredo só sai em `GetCredential`.
fn get_logins(vault: &Vault, origin: &str) -> HostResponse {
    match matching_summaries(vault, origin) {
        Ok(list) => HostResponse::Logins {
            candidates: list
                .into_iter()
                .map(|s| LoginCandidate {
                    entry_uuid: s.uuid,
                    title: s.title,
                    username: s.username,
                    password: String::new(),
                    totp: None,
                })
                .collect(),
        },
        Err(resp) => resp,
    }
}

fn get_credential(vault: &Vault, uuid: Uuid, origin: &str) -> HostResponse {
    let list = match matching_summaries(vault, origin) {
        Ok(l) => l,
        Err(resp) => return resp,
    };
    // Reforça que a entrada pedida realmente pertence ao site de origem.
    let Some(s) = list.into_iter().find(|s| s.uuid == uuid) else {
        return error(ErrorCode::InvalidRequest, "entrada não corresponde a esta origem");
    };
    let Ok(details) = vault.entry_details(uuid, true) else {
        return error(ErrorCode::InvalidRequest, "entrada não encontrada");
    };
    let totp = if s.has_otp {
        vault.totp_now(uuid).ok().map(|o| o.code)
    } else {
        None
    };
    HostResponse::Credential {
        candidate: LoginCandidate {
            entry_uuid: uuid,
            title: s.title,
            username: s.username,
            password: details
                .password
                .map(|p| p.expose_secret().to_owned())
                .unwrap_or_default(),
            totp,
        },
    }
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

fn save_unlocked(unlocked: &UnlockedVault) -> Result<(), String> {
    unlocked
        .vault
        .save(
            &unlocked.path,
            unlocked.master_password.clone(),
            unlocked.keyfile.as_deref(),
        )
        .map_err(|e| e.to_string())
}

fn passkey_create(unlocked: &mut UnlockedVault, req: &CreateCredentialRequest) -> HostResponse {
    let (record, response) = match bkp_passkey::create_credential(req) {
        Ok(v) => v,
        Err(e) => return error(ErrorCode::InvalidRequest, e.to_string()),
    };
    let entry_uuid = match bkp_passkey::store_in_vault(&mut unlocked.vault, None, &record) {
        Ok(u) => u,
        Err(e) => return error(ErrorCode::InternalError, e.to_string()),
    };
    // Só devolve a credencial ao site depois de persistida; senão a passkey seria perdida.
    if let Err(e) = save_unlocked(unlocked) {
        let _ = unlocked.vault.delete_entry(entry_uuid, true);
        return error(ErrorCode::InternalError, e);
    }
    HostResponse::PasskeyCreated { response }
}

fn passkey_get(
    unlocked: &mut UnlockedVault,
    req: &GetAssertionRequest,
    allow_credential_ids: &[String],
) -> HostResponse {
    let mut matches = bkp_passkey::find_in_vault(&unlocked.vault, &req.rp_id, allow_credential_ids);
    if matches.is_empty() {
        // `UserCancelled` faz a extensão recorrer ao autenticador nativo do navegador.
        return error(
            ErrorCode::UserCancelled,
            format!("nenhuma passkey para '{}'", req.rp_id),
        );
    }
    let (entry_uuid, mut record) = matches.swap_remove(0);
    let response = match bkp_passkey::get_assertion(&mut record, req) {
        Ok(r) => r,
        Err(e) => return error(ErrorCode::InvalidRequest, e.to_string()),
    };
    if let Err(e) = bkp_passkey::update_sign_count_in_vault(&mut unlocked.vault, entry_uuid, &record)
    {
        return error(ErrorCode::InternalError, e.to_string());
    }
    if let Err(e) = save_unlocked(unlocked) {
        return error(ErrorCode::InternalError, e);
    }
    HostResponse::PasskeyAssertion { response }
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

    fn test_ctx() -> (IpcContext, Arc<Mutex<Vec<String>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev = Arc::clone(&events);
        let ctx = IpcContext {
            session: Arc::new(Mutex::new(None)),
            paired: Arc::new(Mutex::new(Vec::new())),
            pending: Arc::new(Mutex::new(None)),
            notify: Arc::new(move |name, _| ev.lock().unwrap().push(name.to_owned())),
            persist: Arc::new(|_| {}),
        };
        (ctx, events)
    }

    fn caller(k: &str) -> Caller {
        Caller { key_b64: k.to_owned() }
    }

    #[test]
    fn unpaired_is_rejected_and_ping_reports_state() {
        let (ctx, _) = test_ctx();
        let c = caller("k1");
        match handle_request(ClientRequest::Ping, &ctx, &c) {
            HostResponse::Pong { vault_unlocked, paired, .. } => {
                assert!(!vault_unlocked);
                assert!(!paired);
            }
            other => panic!("inesperado: {other:?}"),
        }
        assert!(matches!(
            handle_request(ClientRequest::GetLogins { origin: "https://a.com".into() }, &ctx, &c),
            HostResponse::Error { code: ErrorCode::PairingRequired, .. }
        ));
    }

    #[test]
    fn pairing_flow() {
        let (ctx, events) = test_ctx();
        let c = caller("k1");
        let HostResponse::PairChallenge { challenge } = handle_request(
            ClientRequest::PairInit { browser_name: "Firefox".into(), client_public_key_b64: String::new() },
            &ctx,
            &c,
        ) else {
            panic!("esperava PairChallenge");
        };
        assert!(challenge.confirmation_code.is_empty());
        assert_eq!(events.lock().unwrap().as_slice(), ["pairing-requested"]);
        let code = ctx.pending.lock().unwrap().as_ref().unwrap().code.clone();

        // chave diferente não confirma
        assert!(matches!(
            handle_request(
                ClientRequest::PairConfirm { browser_id: challenge.browser_id, confirmation_code: code.clone() },
                &ctx,
                &caller("outra"),
            ),
            HostResponse::Error { .. }
        ));
        // código errado
        let wrong = if code == "000000" { "000001" } else { "000000" };
        assert!(matches!(
            handle_request(
                ClientRequest::PairConfirm { browser_id: challenge.browser_id, confirmation_code: wrong.into() },
                &ctx,
                &c,
            ),
            HostResponse::Error { .. }
        ));
        // código certo
        assert!(matches!(
            handle_request(
                ClientRequest::PairConfirm { browser_id: challenge.browser_id, confirmation_code: code },
                &ctx,
                &c,
            ),
            HostResponse::Paired { .. }
        ));
        assert!(matches!(
            handle_request(ClientRequest::Ping, &ctx, &c),
            HostResponse::Pong { paired: true, .. }
        ));
        // pareado, mas cofre bloqueado
        assert!(matches!(
            handle_request(ClientRequest::GetLogins { origin: "https://a.com".into() }, &ctx, &c),
            HostResponse::Error { code: ErrorCode::VaultLocked, .. }
        ));
    }

    #[test]
    fn pairing_locks_after_three_wrong_codes() {
        let (ctx, _) = test_ctx();
        let c = caller("k1");
        let HostResponse::PairChallenge { challenge } = handle_request(
            ClientRequest::PairInit { browser_name: "x".into(), client_public_key_b64: String::new() },
            &ctx,
            &c,
        ) else {
            panic!()
        };
        let code = ctx.pending.lock().unwrap().as_ref().unwrap().code.clone();
        let wrong = if code == "000000" { "000001" } else { "000000" };
        for _ in 0..3 {
            let _ = handle_request(
                ClientRequest::PairConfirm { browser_id: challenge.browser_id, confirmation_code: wrong.into() },
                &ctx,
                &c,
            );
        }
        assert!(ctx.pending.lock().unwrap().is_none());
    }

    #[test]
    fn iso_date_format() {
        let s = now_iso8601();
        assert_eq!(s.len(), 20);
        assert!(s.starts_with("20") && s.ends_with('Z'));
    }

    #[cfg(unix)]
    #[test]
    fn noise_roundtrip_over_socket() {
        let (mut client, server) = std::os::unix::net::UnixStream::pair().unwrap();
        let (ctx, _) = test_ctx();
        let t = std::thread::spawn(move || handle_connection(server, &ctx));

        let (private, public) = NoiseSession::generate_static_keypair().unwrap();
        let mut n = NoiseSession::new_initiator_with_keypair(&private, &public).unwrap();
        write_frame(&mut client, &n.write_handshake(&[]).unwrap()).unwrap();
        n.read_handshake(&read_frame(&mut client).unwrap()).unwrap();
        write_frame(&mut client, &n.write_handshake(&[]).unwrap()).unwrap();
        write_frame(&mut client, &n.encrypt(br#"{"type":"Ping"}"#).unwrap()).unwrap();
        let resp = n.decrypt(&read_frame(&mut client).unwrap()).unwrap();
        let parsed: HostResponse = serde_json::from_slice(&resp).unwrap();
        assert!(matches!(parsed, HostResponse::Pong { vault_unlocked: false, paired: false, .. }));
        t.join().unwrap().unwrap();
    }
}
