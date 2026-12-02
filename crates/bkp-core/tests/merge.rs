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
    assert!(!second.changed(), "segundo merge não deve alterar nada: {second:?}");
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
    assert!(a.entry_details(id, false).is_ok(), "edição mais nova que a exclusão deve sobreviver");
}

#[test]
fn move_propagates() {
    let (mut a, mut b, id) = fork();
    b.create_group("Trabalho").unwrap();
    tick();
    b.move_entry(id, Some("Trabalho")).unwrap();

    let report = a.merge(&b).unwrap();
    assert!(report.moved >= 1, "{report:?}");
    assert_eq!(a.entry_details(id, false).unwrap().summary.group_path, "Trabalho");
}
