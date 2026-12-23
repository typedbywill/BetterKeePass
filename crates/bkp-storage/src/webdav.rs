//! Backend WebDAV (Nextcloud, ownCloud, Synology, `rclone serve webdav`, Apache…).
//!
//! Concorrência: `PUT` com `If-Match: <ETag>` (ou `If-None-Match: *` ao criar). `412` vira
//! [`WriteOutcome::Conflict`]. Servidores sem ETag caem para `Last-Modified` + tamanho, onde a
//! checagem é feita antes do `PUT` (best-effort, há uma janela pequena).

use base64::Engine as _;
use std::{fmt::Write as _, time::Duration};

use secrecy::{ExposeSecret, SecretString};

use crate::{Result, Revision, SiblingRef, Storage, StorageError, WriteOutcome};

/// Configuração de acesso ao arquivo `.kdbx` no servidor.
#[derive(Clone)]
pub struct WebDavConfig {
    /// URL completa do arquivo, ex.: `https://nuvem.exemplo.com/remote.php/dav/files/ana/Cofre.kdbx`.
    pub url: String,
    /// Usuário (no Nextcloud, use uma *senha de aplicativo*).
    pub username: String,
    /// Senha.
    pub password: SecretString,
    /// Permite `http://` fora de loopback (a senha trafega em texto claro!).
    pub allow_insecure_http: bool,
}

/// Arquivo `.kdbx` em um servidor WebDAV.
pub struct WebDav {
    url: String,
    auth: String,
}

/// Resposta já reduzida ao que o backend usa.
struct Resp {
    status: u16,
    headers: std::collections::HashMap<String, String>,
    body: Vec<u8>,
}

/// Tempo máximo por requisição.
const TIMEOUT_SECS: u64 = 30;

/// Prefixo usado quando a revisão vem de `Last-Modified` por falta de ETag.
const LM_PREFIX: &str = "lm:";

impl WebDav {
    /// Valida a configuração e prepara o cliente HTTP.
    pub fn new(cfg: &WebDavConfig) -> Result<Self> {
        let (scheme, host, path) = split_url(&cfg.url)
            .ok_or_else(|| StorageError::InvalidConfig(format!("URL inválida: {}", cfg.url)))?;
        match scheme {
            "https" => {}
            "http" if cfg.allow_insecure_http || is_loopback(host) => {}
            "http" => {
                return Err(StorageError::InvalidConfig(
                    "http:// envia a senha em texto claro; use https:// ou permita explicitamente"
                        .into(),
                ));
            }
            _ => {
                return Err(StorageError::InvalidConfig(
                    "a URL deve começar com https://".into(),
                ));
            }
        }
        if path.len() <= 1 || path.ends_with('/') {
            return Err(StorageError::InvalidConfig(
                "a URL deve apontar para o arquivo .kdbx, não para uma pasta".into(),
            ));
        }

        let token = base64::engine::general_purpose::STANDARD.encode(format!(
            "{}:{}",
            cfg.username,
            cfg.password.expose_secret()
        ));
        Ok(Self {
            url: cfg.url.clone(),
            auth: format!("Basic {token}"),
        })
    }

    /// Confere URL e credenciais: `Ok` se o arquivo existe ou se a pasta pai responde.
    pub fn test_connection(&self) -> Result<()> {
        match self.revision() {
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: &[u8],
    ) -> Result<Resp> {
        let method = attohttpc::Method::from_bytes(method.as_bytes())
            .map_err(|e| StorageError::InvalidConfig(e.to_string()))?;
        let invalid = |e: attohttpc::Error| StorageError::InvalidConfig(e.to_string());
        let mut req = attohttpc::RequestBuilder::try_new(method, url)
            .map_err(invalid)?
            .header(
                attohttpc::header::AUTHORIZATION,
                attohttpc::header::HeaderValue::from_str(&self.auth)
                    .map_err(|e| StorageError::InvalidConfig(e.to_string()))?,
            )
            .timeout(Duration::from_secs(TIMEOUT_SECS))
            // Nunca segue redirecionamentos: reenviaria a senha para outro host.
            .follow_redirects(false);
        for (k, v) in headers {
            let name = attohttpc::header::HeaderName::from_bytes(k.as_bytes())
                .map_err(|e| StorageError::InvalidConfig(e.to_string()))?;
            let value = attohttpc::header::HeaderValue::from_str(v)
                .map_err(|e| StorageError::InvalidConfig(e.to_string()))?;
            req = req.header(name, value);
        }
        let resp = req
            .bytes(body)
            .send()
            .map_err(|e| StorageError::Unavailable(e.to_string()))?;

        let status = resp.status().as_u16();
        match status {
            401 | 403 => return Err(StorageError::Unauthorized),
            429 | 500..=599 => {
                return Err(StorageError::Unavailable(format!(
                    "o servidor respondeu HTTP {status}"
                )));
            }
            301 | 302 | 303 | 307 | 308 => {
                return Err(StorageError::InvalidConfig(format!(
                    "o servidor redirecionou (HTTP {status}); use a URL final do arquivo"
                )));
            }
            _ => {}
        }
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
            .collect();
        let body = resp
            .bytes()
            .map_err(|e| StorageError::Unavailable(e.to_string()))?;
        Ok(Resp {
            status,
            headers,
            body,
        })
    }

    fn parent_url(&self) -> &str {
        self.url.rsplit_once('/').map_or(&self.url, |(p, _)| p)
    }

    fn file_name(&self) -> String {
        percent_decode(self.url.rsplit('/').next().unwrap_or_default())
    }
}

fn is_loopback(host: &str) -> bool {
    host == "localhost" || host == "127.0.0.1" || host == "[::1]" || host == "::1"
}

fn revision_from(resp: &Resp) -> Revision {
    let get = |name: &str| resp.headers.get(name).cloned();
    let etag = get("etag")
        .or_else(|| get("oc-etag"))
        .or_else(|| get("last-modified").map(|lm| format!("{LM_PREFIX}{lm}")));
    Revision {
        etag,
        mtime_ns: None,
        size: get("content-length").and_then(|v| v.parse().ok()),
    }
}

/// Divide `scheme://host[:porta]/caminho` (sem credenciais embutidas).
fn split_url(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let slash = rest.find('/')?;
    let (authority, path) = rest.split_at(slash);
    if authority.is_empty() || authority.contains('@') || authority.contains(char::is_whitespace) {
        return None;
    }
    let host = if let Some(end) = authority.find(']') {
        &authority[..=end]
    } else {
        authority.split(':').next()?
    };
    Some((scheme, host, path))
}

fn has_real_etag(rev: &Revision) -> bool {
    rev.etag
        .as_deref()
        .is_some_and(|e| !e.starts_with(LM_PREFIX))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Extrai os `<href>` de uma resposta `PROPFIND` (qualquer prefixo de namespace).
fn parse_hrefs(xml: &str) -> Vec<String> {
    let lower = xml.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find("href>") {
        let start = pos + rel + "href>".len();
        // Tag de fechamento (`</d:href>`): o trecho depois do último `<` começa com `/`.
        let before = &lower[..start - "href>".len()];
        let is_closing = before
            .rsplit('<')
            .next()
            .is_some_and(|t| t.starts_with('/'));
        if let Some(end_rel) = lower[start..].find('<') {
            if !is_closing {
                out.push(xml[start..start + end_rel].trim().to_owned());
            }
            pos = start + end_rel;
        } else {
            break;
        }
    }
    out
}

impl Storage for WebDav {
    fn revision(&self) -> Result<Option<Revision>> {
        let resp = self.request("HEAD", &self.url, &[], &[])?;
        match resp.status {
            404 | 410 => Ok(None),
            200..=299 => Ok(Some(revision_from(&resp))),
            c => Err(StorageError::Unavailable(format!("HEAD retornou HTTP {c}"))),
        }
    }

    fn read(&self) -> Result<(Vec<u8>, Revision)> {
        let resp = self.request("GET", &self.url, &[], &[])?;
        match resp.status {
            200..=299 => {
                let rev = revision_from(&resp);
                Ok((resp.body, rev))
            }
            404 | 410 => Err(StorageError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "arquivo do cofre não existe no servidor",
            ))),
            c => Err(StorageError::Unavailable(format!("GET retornou HTTP {c}"))),
        }
    }

    fn write_if_match(&self, bytes: &[u8], expected: Option<&Revision>) -> Result<WriteOutcome> {
        let mut headers: Vec<(&str, String)> =
            vec![("Content-Type", "application/octet-stream".into())];
        match expected {
            None => headers.push(("If-None-Match", "*".into())),
            Some(rev) if has_real_etag(rev) => {
                headers.push(("If-Match", rev.etag.clone().unwrap_or_default()));
            }
            Some(rev) => {
                // Sem ETag: confere antes do PUT (best-effort).
                if self.revision()?.as_ref() != Some(rev) {
                    return Ok(WriteOutcome::Conflict);
                }
            }
        }

        let resp = self.request("PUT", &self.url, &headers, bytes)?;
        match resp.status {
            412 | 409 => Ok(WriteOutcome::Conflict),
            200..=299 => {
                let from_put = revision_from(&resp);
                if from_put.etag.is_some() {
                    return Ok(WriteOutcome::Written(Revision {
                        size: Some(bytes.len() as u64),
                        ..from_put
                    }));
                }
                Ok(WriteOutcome::Written(self.revision()?.unwrap_or_default()))
            }
            c => Err(StorageError::Unavailable(format!("PUT retornou HTTP {c}"))),
        }
    }

    fn list_conflict_siblings(&self) -> Result<Vec<SiblingRef>> {
        let body = br#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:"><d:prop><d:getlastmodified/></d:prop></d:propfind>"#;
        let resp = self.request(
            "PROPFIND",
            self.parent_url(),
            &[
                ("Depth", "1".into()),
                ("Content-Type", "application/xml".into()),
            ],
            body,
        )?;
        if !matches!(resp.status, 200..=299) {
            // 404/405 etc.: servidor não lista a pasta; sem cópias conflitantes detectáveis.
            return Ok(Vec::new());
        }
        let xml = String::from_utf8_lossy(&resp.body).into_owned();

        let main = self.file_name();
        let (stem, ext) = match main.rsplit_once('.') {
            Some((s, e)) => (s.to_owned(), e.to_owned()),
            None => (main.clone(), String::new()),
        };
        let mut out: Vec<SiblingRef> = parse_hrefs(&xml)
            .into_iter()
            .filter_map(|href| {
                let name = percent_decode(href.trim_end_matches('/').rsplit('/').next()?);
                crate::local::is_conflict_name(&name, &stem, &ext).then(|| SiblingRef {
                    id: format!("{}/{}", self.parent_url(), percent_encode(&name)),
                    name,
                })
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out.dedup();
        Ok(out)
    }

    fn read_sibling(&self, sibling: &SiblingRef) -> Result<Vec<u8>> {
        let resp = self.request("GET", &sibling.id, &[], &[])?;
        if matches!(resp.status, 200..=299) {
            Ok(resp.body)
        } else {
            Err(StorageError::Unavailable(format!(
                "GET da cópia conflitante retornou HTTP {}",
                resp.status
            )))
        }
    }

    fn archive_sibling(&self, sibling: &SiblingRef) -> Result<()> {
        let dest = format!("{}.merged", sibling.id);
        let resp = self.request(
            "MOVE",
            &sibling.id,
            &[("Destination", dest), ("Overwrite", "T".into())],
            &[],
        )?;
        if matches!(resp.status, 200..=299) {
            Ok(())
        } else {
            Err(StorageError::Unavailable(format!(
                "MOVE retornou HTTP {}",
                resp.status
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_hrefs, percent_decode, percent_encode};

    #[test]
    fn hrefs_are_extracted_with_any_prefix() {
        let xml = "<d:multistatus><d:response><d:href>/dav/Cofre.kdbx</d:href></d:response>\
                   <D:response><D:href>/dav/Cofre.sync-conflict-1.kdbx</D:href></D:response>\
                   <response><href>/dav/a%20b.kdbx</href></response></d:multistatus>";
        assert_eq!(
            parse_hrefs(xml),
            [
                "/dav/Cofre.kdbx",
                "/dav/Cofre.sync-conflict-1.kdbx",
                "/dav/a%20b.kdbx"
            ]
        );
    }

    #[test]
    fn percent_roundtrip() {
        let name = "Cofre (conflicted copy 2024-01-01).kdbx";
        assert_eq!(percent_decode(&percent_encode(name)), name);
    }
}
