//! Cenários de sincronização com `LocalFile` (equivale a Syncthing sobre uma pasta).

use std::{fs, path::PathBuf, thread::sleep, time::Duration};

use bkp_core::{EntryPatch, NewEntry, Vault};
use bkp_storage::{
    Credentials, DeviceIdentity, LocalFile, Revision, Storage, StorageError, SyncEngine,
    SyncStatus, WriteOutcome,
};
use secrecy::SecretString;

fn creds() -> Credentials {
    Credentials {
        password: Some(SecretString::from("mestre".to_owned())),
        keyfile: None,
    }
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
    NewEntry {
        title: title.to_owned(),
        ..NewEntry::default()
    }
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
    let titles: Vec<_> = final_vault
        .list(None, true)
        .unwrap()
        .into_iter()
        .map(|e| e.title)
        .collect();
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
        .edit_entry(
            id,
            EntryPatch {
                notes: Some("offline".to_owned()),
                ..EntryPatch::default()
            },
        )
        .unwrap();
    let sib = dir.join("Cofre.sync-conflict-20260101-120000-ABCDEFG.kdbx");
    other.save(&sib, creds().password, None).unwrap();

    let r = eng.sync(&mut mine, &creds(), false).unwrap();
    assert_eq!(r.siblings_merged, 1);
    assert_eq!(r.status, SyncStatus::Pushed);
    assert!(!sib.exists());
    assert!(
        dir.join("Cofre.sync-conflict-20260101-120000-ABCDEFG.kdbx.merged")
            .exists()
    );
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
    assert_eq!(
        storage.write_if_match(b"x", Some(&rev)).unwrap(),
        WriteOutcome::Conflict
    );
    assert_eq!(fs::read(&path).unwrap(), b"mudou por fora");
    // Arquivo inexistente exige expected = None.
    let missing = LocalFile::new(dir.join("novo.kdbx"));
    assert_eq!(
        missing
            .write_if_match(b"x", Some(&Revision::default()))
            .unwrap(),
        WriteOutcome::Conflict
    );
    assert!(matches!(
        missing.write_if_match(b"x", None).unwrap(),
        WriteOutcome::Written(_)
    ));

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
    assert_eq!(
        fs::read_dir(bdir).unwrap().count(),
        2,
        "rotação mantém só 2"
    );
}

fn device(id: &str, name: &str) -> DeviceIdentity {
    DeviceIdentity {
        id: id.to_owned(),
        name: name.to_owned(),
        platform: "linux".to_owned(),
        app_version: "0.1.1".to_owned(),
    }
}

#[test]
fn other_vault_in_storage_is_refused_not_merged() {
    let dir = tmpdir("mismatch");
    let (path, _) = seed(&dir);
    let (mut mine, mut eng) = SyncEngine::open(LocalFile::new(&path), &creds()).unwrap();
    let mine_id = mine.vault_id();

    // Outro cofre (mesma senha!) substitui o arquivo.
    tick();
    let mut stranger = Vault::create(Some("Outro"));
    stranger.add_entry(None, new_entry("Intruso")).unwrap();
    stranger.save(&path, creds().password, None).unwrap();

    let err = eng.sync(&mut mine, &creds(), false).unwrap_err();
    match err {
        StorageError::VaultMismatch { expected, found } => {
            assert_eq!(expected, mine_id);
            assert_ne!(found, mine_id);
        }
        other => panic!("esperava VaultMismatch, veio {other:?}"),
    }
    // Nada do outro cofre entrou, e o erro aparece no estado.
    assert_eq!(mine.search("Intruso").len(), 0);
    assert!(eng.state().last_error.is_some());
}

#[test]
fn expect_vault_checks_the_opened_vault_against_the_profile() {
    let dir = tmpdir("expect");
    let (path, _) = seed(&dir);
    let (vault, mut eng) = SyncEngine::open(LocalFile::new(&path), &creds()).unwrap();
    eng.expect_vault(&vault, Some(&vault.vault_id())).unwrap();
    eng.expect_vault(&vault, None).unwrap();
    assert!(matches!(
        eng.expect_vault(&vault, Some("00000000-0000-0000-0000-000000000000")),
        Err(StorageError::VaultMismatch { .. })
    ));
}

#[test]
fn two_devices_converge_and_both_are_registered() {
    let dir = tmpdir("devices");
    let (path, _) = seed(&dir);
    let (mut a, ea) = SyncEngine::open(LocalFile::new(&path), &creds()).unwrap();
    let mut ea = ea.with_device(device("aaaa-1", "Notebook"));
    let (mut b, eb) = SyncEngine::open(LocalFile::new(&path), &creds()).unwrap();
    let mut eb = eb.with_device(device("bbbb-2", "Celular"));

    a.add_entry(None, new_entry("Do notebook")).unwrap();
    assert_eq!(
        ea.sync(&mut a, &creds(), true).unwrap().status,
        SyncStatus::Pushed
    );

    b.add_entry(None, new_entry("Do celular")).unwrap();
    eb.sync(&mut b, &creds(), true).unwrap();
    // `a` puxa o que `b` gravou.
    ea.sync(&mut a, &creds(), false).unwrap();

    for v in [&a, &b] {
        assert_eq!(v.search("Do notebook").len(), 1);
        assert_eq!(v.search("Do celular").len(), 1);
    }
    let on_disk = Vault::open(&path, creds().password, None).unwrap();
    let names: Vec<_> = on_disk.list_devices().into_iter().map(|d| d.name).collect();
    assert!(
        names.contains(&"Notebook".to_owned()) && names.contains(&"Celular".to_owned()),
        "{names:?}"
    );
}

#[test]
fn up_to_date_cycle_does_not_rewrite_the_file() {
    let dir = tmpdir("noop-device");
    let (path, _) = seed(&dir);
    let (mut v, eng) = SyncEngine::open(LocalFile::new(&path), &creds()).unwrap();
    let mut eng = eng.with_device(device("aaaa-1", "Notebook"));
    // O primeiro ciclo registra o dispositivo (heartbeat); o seguinte não pode gravar de novo.
    assert_eq!(
        eng.sync(&mut v, &creds(), false).unwrap().status,
        SyncStatus::Pushed
    );
    let before = fs::metadata(&path).unwrap().modified().unwrap();
    let rev = eng.last_revision().cloned();
    assert_eq!(
        eng.sync(&mut v, &creds(), false).unwrap().status,
        SyncStatus::UpToDate
    );
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
    assert_eq!(eng.last_revision().cloned(), rev);
    assert!(eng.state().last_success_at.is_some());
    assert!(eng.state().last_error.is_none());
}
