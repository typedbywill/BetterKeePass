//! Cenários de sincronização com `LocalFile` (equivale a Syncthing sobre uma pasta).

use std::{fs, path::PathBuf, thread::sleep, time::Duration};

use bkp_core::{EntryPatch, NewEntry, Vault};
use bkp_storage::{Credentials, LocalFile, Revision, Storage, SyncEngine, SyncStatus, WriteOutcome};
use secrecy::SecretString;

fn creds() -> Credentials {
    Credentials { password: Some(SecretString::from("mestre".to_owned())), keyfile: None }
}

fn tmpdir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bkp-storage-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn tick() {
    sleep(Duration::from_millis(1100));
}

fn new_entry(title: &str) -> NewEntry {
    NewEntry { title: title.to_owned(), ..NewEntry::default() }
}

/// Cria o arquivo base com uma entrada "Base" e devolve (caminho, uuid).
fn seed(dir: &std::path::Path) -> (PathBuf, uuid::Uuid) {
    let path = dir.join("Cofre.kdbx");
    let mut v = Vault::create(Some("Sync"));
    let id = v.add_entry(None, new_entry("Base")).unwrap();
    v.save(&path, creds().password, None).unwrap();
    (path, id)
}

#[test]
fn up_to_date_does_nothing() {
    let dir = tmpdir("noop");
    let (path, _) = seed(&dir);
    let (mut v, mut eng) = SyncEngine::open(LocalFile::new(&path), &creds()).unwrap();
    let r = eng.sync(&mut v, &creds(), false).unwrap();
    assert_eq!(r.status, SyncStatus::UpToDate);
}

#[test]
fn external_change_is_pulled_without_overwriting() {
    let dir = tmpdir("pull");
    let (path, _) = seed(&dir);
    let (mut mine, mut eng) = SyncEngine::open(LocalFile::new(&path), &creds()).unwrap();

    // "Outro dispositivo" (Syncthing) grava uma entrada nova no arquivo.
    tick();
    let mut other = Vault::open(&path, creds().password, None).unwrap();
    other.add_entry(None, new_entry("Do celular")).unwrap();
    other.save(&path, creds().password, None).unwrap();

    assert!(eng.remote_changed().unwrap());
    let r = eng.sync(&mut mine, &creds(), false).unwrap();
    assert_eq!(r.status, SyncStatus::Pulled);
    assert_eq!(r.merge.added, 1);
    assert!(!eng.remote_changed().unwrap());
}

#[test]
fn local_edit_and_remote_edit_both_survive() {
    let dir = tmpdir("both");
    let (path, _) = seed(&dir);
    let (mut mine, mut eng) = SyncEngine::open(LocalFile::new(&path), &creds()).unwrap();

    tick();
    let mut other = Vault::open(&path, creds().password, None).unwrap();
    other.add_entry(None, new_entry("Remota")).unwrap();
    other.save(&path, creds().password, None).unwrap();

    mine.add_entry(None, new_entry("Local")).unwrap();
    let r = eng.sync(&mut mine, &creds(), true).unwrap();
    assert_eq!(r.status, SyncStatus::Pushed);

    let final_vault = Vault::open(&path, creds().password, None).unwrap();
    let titles: Vec<_> = final_vault.list(None, true).unwrap().into_iter().map(|e| e.title).collect();
    assert!(titles.contains(&"Remota".to_owned()), "{titles:?}");
    assert!(titles.contains(&"Local".to_owned()), "{titles:?}");
}

#[test]
fn syncthing_conflict_copy_is_absorbed_and_archived() {
    let dir = tmpdir("sib");
    let (path, id) = seed(&dir);
    let (mut mine, mut eng) = SyncEngine::open(LocalFile::new(&path), &creds()).unwrap();

    // Cópia conflitante com uma edição feita offline em outro dispositivo.
    tick();
    let mut other = Vault::open(&path, creds().password, None).unwrap();
    other
        .edit_entry(id, EntryPatch { notes: Some("offline".to_owned()), ..EntryPatch::default() })
        .unwrap();
    let sib = dir.join("Cofre.sync-conflict-20260101-120000-ABCDEFG.kdbx");
    other.save(&sib, creds().password, None).unwrap();

    let r = eng.sync(&mut mine, &creds(), false).unwrap();
    assert_eq!(r.siblings_merged, 1);
    assert_eq!(r.status, SyncStatus::Pushed);
    assert!(!sib.exists());
    assert!(dir.join("Cofre.sync-conflict-20260101-120000-ABCDEFG.kdbx.merged").exists());
    let notes = Vault::open(&path, creds().password, None)
        .unwrap()
        .entry_details(id, false)
        .unwrap()
        .notes;
    assert_eq!(notes, "offline");
}

#[test]
fn stale_write_is_rejected_and_backup_is_kept() {
    let dir = tmpdir("stale");
    let (path, _) = seed(&dir);
    let storage = LocalFile::new(&path);
    let (_, rev) = storage.read().unwrap();

    tick();
    fs::write(&path, b"mudou por fora").unwrap();
    assert_eq!(storage.write_if_match(b"x", Some(&rev)).unwrap(), WriteOutcome::Conflict);
    assert_eq!(fs::read(&path).unwrap(), b"mudou por fora");
    // Arquivo inexistente exige expected = None.
    let missing = LocalFile::new(dir.join("novo.kdbx"));
    assert_eq!(missing.write_if_match(b"x", Some(&Revision::default())).unwrap(), WriteOutcome::Conflict);
    assert!(matches!(missing.write_if_match(b"x", None).unwrap(), WriteOutcome::Written(_)));

    // Backup antes de sobrescrever.
    let (path2, _) = seed(&tmpdir("bkp"));
    let bdir = dir.join("backups");
    let (mut v, eng) = SyncEngine::open(LocalFile::new(&path2), &creds()).unwrap();
    let mut eng = eng.with_backups(bdir.clone(), 2);
    for i in 0..3 {
        v.add_entry(None, new_entry(&format!("n{i}"))).unwrap();
        eng.sync(&mut v, &creds(), true).unwrap();
        sleep(Duration::from_millis(5));
    }
    assert_eq!(fs::read_dir(bdir).unwrap().count(), 2, "rotação mantém só 2");
}
