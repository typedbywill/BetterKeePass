//! Cenários de merge entre duas cópias divergentes do MESMO cofre (sync multi-dispositivo).

use std::{thread::sleep, time::Duration};

use bkp_core::{EntryPatch, NewEntry, Vault};
use secrecy::{ExposeSecret, SecretString};
use uuid::Uuid;

fn pw() -> SecretString {
    SecretString::from("mestre".to_owned())
}

/// Cria o cofre base com uma entrada e devolve duas cópias independentes dele.
fn fork() -> (Vault, Vault, Uuid) {
    let mut base = Vault::create(Some("Sync"));
    let id = base
        .add_entry(
            Some("Contas"),
            NewEntry {
                title: "GitHub".to_owned(),
                username: Some("octocat".to_owned()),
                password: Some(SecretString::from("p1".to_owned())),
                ..NewEntry::default()
            },
        )
        .unwrap();
    let bytes = base.save_to_bytes(Some(pw()), None).unwrap();
    let a = Vault::open_from_bytes(&bytes, Some(pw()), None).unwrap();
    let b = Vault::open_from_bytes(&bytes, Some(pw()), None).unwrap();
    (a, b, id)
}

fn tick() {
    // KDBX guarda timestamps em segundos.
    sleep(Duration::from_millis(1100));
}

fn password_of(v: &Vault, id: Uuid) -> String {
    v.entry_details(id, true)
        .unwrap()
        .password
        .map(|p| p.expose_secret().to_owned())
        .unwrap_or_default()
}

#[test]
fn newer_edit_wins_and_old_revision_goes_to_history() {
    let (mut a, mut b, id) = fork();
    tick();
    b.edit_entry(
        id,
        EntryPatch {
            password: Some(SecretString::from("p2".to_owned())),
            ..EntryPatch::default()
        },
    )
    .unwrap();

    let report = a.merge(&b).unwrap();
    assert_eq!(report.updated, 1);
    assert_eq!(password_of(&a, id), "p2");
    assert_ne!(a.entry_history(id).unwrap().len(), 0);
}

#[test]
fn merge_is_idempotent() {
    let (mut a, mut b, id) = fork();
    tick();
    b.edit_entry(
        id,
        EntryPatch {
            username: Some("novo".to_owned()),
            ..EntryPatch::default()
        },
    )
    .unwrap();
    b.add_entry(
        None,
        NewEntry {
            title: "Extra".to_owned(),
            ..NewEntry::default()
        },
    )
    .unwrap();

    let first = a.merge(&b).unwrap();
    assert!(first.changed());
    let second = a.merge(&b).unwrap();
    assert!(
        !second.changed(),
        "segundo merge não deve alterar nada: {second:?}"
    );
}

#[test]
fn deletion_on_other_side_propagates() {
    let (mut a, mut b, id) = fork();
    tick();
    b.delete_entry(id, true).unwrap();

    let report = a.merge(&b).unwrap();
    assert_eq!(report.deleted, 1);
    assert!(a.entry_details(id, false).is_err());
}

#[test]
fn edit_after_remote_deletion_keeps_entry() {
    let (mut a, mut b, id) = fork();
    tick();
    b.delete_entry(id, true).unwrap();
    tick();
    a.edit_entry(
        id,
        EntryPatch {
            notes: Some("editei depois".to_owned()),
            ..EntryPatch::default()
        },
    )
    .unwrap();

    a.merge(&b).unwrap();
    assert!(
        a.entry_details(id, false).is_ok(),
        "edição mais nova que a exclusão deve sobreviver"
    );
}

#[test]
fn move_propagates() {
    let (mut a, mut b, id) = fork();
    b.create_group("Trabalho").unwrap();
    tick();
    b.move_entry(id, Some("Trabalho")).unwrap();

    let report = a.merge(&b).unwrap();
    assert!(report.moved >= 1, "{report:?}");
    assert_eq!(
        a.entry_details(id, false).unwrap().summary.group_path,
        "Trabalho"
    );
}

// ---------- Registro de dispositivos ----------

#[test]
fn vault_id_is_shared_by_copies_and_differs_between_vaults() {
    let (a, b, _) = fork();
    assert_eq!(a.vault_id(), b.vault_id());
    assert_ne!(a.vault_id(), Vault::create(Some("Outro")).vault_id());
}

#[test]
fn device_registry_is_united_and_survives_save() {
    let (mut a, mut b, _) = fork();
    a.register_device("aaaa-1", "Notebook", "linux", "0.1.1")
        .unwrap();
    b.register_device("bbbb-2", "Celular", "android", "0.1.1")
        .unwrap();

    a.merge(&b).unwrap();
    b.merge(&a).unwrap();
    for v in [&a, &b] {
        let ids: Vec<_> = v.list_devices().into_iter().map(|d| d.id).collect();
        assert_eq!(ids.len(), 2, "{ids:?}");
        assert!(ids.contains(&"aaaa-1".to_owned()) && ids.contains(&"bbbb-2".to_owned()));
    }

    let bytes = a.save_to_bytes(Some(pw()), None).unwrap();
    let reopened = Vault::open_from_bytes(&bytes, Some(pw()), None).unwrap();
    let phone = reopened
        .list_devices()
        .into_iter()
        .find(|d| d.id == "bbbb-2")
        .unwrap();
    assert_eq!(
        (phone.name.as_str(), phone.platform.as_str()),
        ("Celular", "android")
    );
}

#[test]
fn forgotten_device_does_not_come_back_on_merge() {
    let (mut a, mut b, _) = fork();
    b.register_device("bbbb-2", "Celular", "android", "0.1.1")
        .unwrap();
    a.merge(&b).unwrap();
    assert_eq!(a.list_devices().len(), 1);

    tick();
    a.forget_device("bbbb-2").unwrap();
    assert_eq!(a.list_devices(), []);

    // `b` ainda tem o registro antigo: o merge não pode ressuscitá-lo.
    a.merge(&b).unwrap();
    assert_eq!(a.list_devices(), []);
    // E a lápide chega a `b`.
    b.merge(&a).unwrap();
    assert_eq!(b.list_devices(), []);
}

#[test]
fn newer_device_record_wins() {
    let (mut a, mut b, _) = fork();
    a.register_device("aaaa-1", "Nome velho", "linux", "0.1.0")
        .unwrap();
    b.merge(&a).unwrap();
    tick();
    a.register_device("aaaa-1", "Nome novo", "linux", "0.1.1")
        .unwrap();
    b.merge(&a).unwrap();
    assert_eq!(b.list_devices()[0].name, "Nome novo");
}

#[test]
fn invalid_device_id_is_rejected() {
    let mut v = Vault::create(None);
    assert!(v.register_device("../x", "n", "linux", "1").is_err());
    assert!(v.forget_device("",).is_err());
}
