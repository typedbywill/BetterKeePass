//! Backend de arquivo local (inclui pastas sincronizadas por Syncthing, Nextcloud, Dropbox…).

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use crate::{Result, Revision, SiblingRef, Storage, WriteOutcome};

/// Arquivo `.kdbx` em disco.
#[derive(Debug, Clone)]
pub struct LocalFile {
    path: PathBuf,
}

impl LocalFile {
    /// Cria o backend para `path`.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Caminho do arquivo principal.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn revision_of(path: &Path) -> Result<Option<Revision>> {
        match fs::metadata(path) {
            Ok(meta) => {
                let mtime_ns = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .and_then(|d| i64::try_from(d.as_nanos()).ok());
                Ok(Some(Revision {
                    etag: None,
                    mtime_ns,
                    size: Some(meta.len()),
                }))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn parent(&self) -> &Path {
        self.path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }

    /// `(stem, extensão)` do arquivo principal, ex.: `("Cofre", "kdbx")`.
    fn stem_ext(&self) -> (String, String) {
        let stem = self
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ext = self
            .path
            .extension()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        (stem, ext)
    }
}

/// Reconhece o nome de uma cópia conflitante do arquivo `stem.ext`.
///
/// - Syncthing: `stem.sync-conflict-20240101-120000-ABCDEFG.ext`
/// - Nextcloud: `stem (conflicted copy 2024-01-01 120000).ext`
/// - Dropbox: `stem (Conflicted copy de fulano 2024-01-01).ext`
pub(crate) fn is_conflict_name(name: &str, stem: &str, ext: &str) -> bool {
    let suffix = if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    };
    if !name.ends_with(&suffix) || name.len() <= stem.len() + suffix.len() {
        return false;
    }
    let Some(rest) = name.strip_prefix(stem) else {
        return false;
    };
    let middle = &rest[..rest.len() - suffix.len()];
    middle.starts_with(".sync-conflict-")
        || (middle.starts_with(" (") && middle.to_lowercase().contains("conflicted copy"))
}

impl Storage for LocalFile {
    fn revision(&self) -> Result<Option<Revision>> {
        Self::revision_of(&self.path)
    }

    fn read(&self) -> Result<(Vec<u8>, Revision)> {
        // Revisão lida ANTES do conteúdo: se o arquivo mudar no meio, a próxima escrita condicional
        // detecta a diferença em vez de sobrescrever.
        let rev = Self::revision_of(&self.path)?.ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "arquivo do cofre não existe")
        })?;
        let bytes = fs::read(&self.path)?;
        Ok((bytes, rev))
    }

    fn write_if_match(&self, bytes: &[u8], expected: Option<&Revision>) -> Result<WriteOutcome> {
        if Self::revision_of(&self.path)?.as_ref() != expected {
            return Ok(WriteOutcome::Conflict);
        }

        let nonce = getrandom::u64()?;
        let tmp = self
            .parent()
            .join(format!(".bkp-tmp-{}-{nonce:016x}", std::process::id()));
        let result = (|| -> Result<()> {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts.open(&tmp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &self.path)?;
            Ok(())
        })();
        if let Err(e) = result {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }

        let rev = Self::revision_of(&self.path)?.unwrap_or_default();
        Ok(WriteOutcome::Written(rev))
    }

    fn list_conflict_siblings(&self) -> Result<Vec<SiblingRef>> {
        let (stem, ext) = self.stem_ext();
        let mut out = Vec::new();
        let entries = match fs::read_dir(self.parent()) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e.into()),
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_conflict_name(&name, &stem, &ext) {
                out.push(SiblingRef {
                    id: entry.path().to_string_lossy().into_owned(),
                    name,
                });
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn read_sibling(&self, sibling: &SiblingRef) -> Result<Vec<u8>> {
        Ok(fs::read(&sibling.id)?)
    }

    fn archive_sibling(&self, sibling: &SiblingRef) -> Result<()> {
        let from = PathBuf::from(&sibling.id);
        let mut to = from.clone().into_os_string();
        to.push(".merged");
        fs::rename(from, PathBuf::from(to))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::is_conflict_name;

    #[test]
    fn recognizes_conflict_names() {
        let (s, e) = ("Cofre", "kdbx");
        assert!(is_conflict_name(
            "Cofre.sync-conflict-20240101-120000-ABCDEFG.kdbx",
            s,
            e
        ));
        assert!(is_conflict_name(
            "Cofre (conflicted copy 2024-01-01 120000).kdbx",
            s,
            e
        ));
        assert!(is_conflict_name(
            "Cofre (Conflicted copy de Ana 2024-01-01).kdbx",
            s,
            e
        ));
        assert!(!is_conflict_name("Cofre.kdbx", s, e));
        assert!(!is_conflict_name("Cofre2.kdbx", s, e));
        assert!(!is_conflict_name(
            "Cofre.sync-conflict-20240101-120000-ABCDEFG.kdbx.merged",
            s,
            e
        ));
        assert!(!is_conflict_name(
            "Outro.sync-conflict-20240101-120000-ABCDEFG.kdbx",
            s,
            e
        ));
    }
}
