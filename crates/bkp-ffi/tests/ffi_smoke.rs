use std::path::Path;

use bkp_ffi::{
    BkpError, CustomFieldInputDto, EntryPatchDto, NewEntryDto, PasskeyAlgorithmDto,
    PasskeyCreateRequestDto, PasswordOptionsDto, SyncStatusDto, VaultHandle, WebDavProfileDto,
    generate_passphrase, generate_password, test_webdav_connection,
};
use bkp_storage::testing::{MockWebDav, PASS, USER};
use std::sync::atomic::Ordering;

#[test]
fn open_fixture_and_inspect_entries() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../bkp-core/tests/fixtures/keepassxc.kdbx");
    let bytes = std::fs::read(fixture).unwrap();

    // Senha errada -> WrongKey
    assert!(matches!(
        VaultHandle::open(bytes.clone(), Some("wrong".to_owned()), None),
        Err(BkpError::WrongKey)
    ));

    // Bytes inválidos -> Corrupt
    assert!(matches!(
        VaultHandle::open(b"not-a-kdbx-file".to_vec(), Some("test".to_owned()), None),
        Err(BkpError::Corrupt { .. })
    ));

    let handle = VaultHandle::open(bytes, Some("test".to_owned()), None).unwrap();
    let entries = handle.search(String::new()).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].title, "SampleEntry");

    let details = handle.entry_details(entries[0].uuid.clone()).unwrap();
    assert_eq!(details.summary.username, "alice");
    assert_eq!(
        handle.reveal_password(entries[0].uuid.clone()).unwrap(),
        "fixture-pass-123"
    );

    handle.lock();
    assert!(handle.is_locked());
    assert!(matches!(
        handle.search(String::new()),
        Err(BkpError::Locked)
    ));
}

#[test]
fn crud_autofill_passkey_and_generators() {
    let handle = VaultHandle::create(
        Some("Android FFI".to_owned()),
        Some("master-123".to_owned()),
        None,
    )
    .unwrap();

    let pw = generate_password(PasswordOptionsDto {
        length: 24,
        lowercase: true,
        uppercase: true,
        digits: true,
        symbols: true,
        exclude_ambiguous: true,
    })
    .unwrap();
    assert_eq!(pw.len(), 24);

    let phrase = generate_passphrase(4, "-".to_owned()).unwrap();
    assert_eq!(phrase.split('-').count(), 4);

    let uuid = handle
        .add_entry(NewEntryDto {
            group_path: Some("Redes".to_owned()),
            title: "GitHub".to_owned(),
            username: Some("octocat".to_owned()),
            password: Some(pw),
            url: Some("https://github.com/login".to_owned()),
            notes: Some("Nota".to_owned()),
            tags: vec!["Dev".to_owned()],
            custom_fields: vec![CustomFieldInputDto {
                name: "AndroidApp".to_owned(),
                value: "com.github.android".to_owned(),
                protected: false,
            }],
        })
        .unwrap();

    let by_domain = handle
        .find_by_url_or_package(Some("github.com".to_owned()), None)
        .unwrap();
    assert_eq!(by_domain.len(), 1);
    assert_eq!(by_domain[0].uuid, uuid);

    let by_pkg = handle
        .find_by_url_or_package(None, Some("com.github.android".to_owned()))
        .unwrap();
    assert_eq!(by_pkg.len(), 1);

    handle
        .update_entry(
            uuid.clone(),
            EntryPatchDto {
                title: Some("GitHub Corp".to_owned()),
                username: None,
                password: None,
                url: None,
                notes: None,
                tags: None,
                custom_fields: vec![],
                remove_custom_fields: vec![],
            },
        )
        .unwrap();
    assert_eq!(handle.history(uuid.clone()).unwrap().len(), 1);

    // Passkey create + assertion
    let created = handle
        .passkey_create(PasskeyCreateRequestDto {
            rp_id: "webauthn.io".to_owned(),
            rp_name: "WebAuthn.io".to_owned(),
            username: "octocat".to_owned(),
            user_display_name: "Octocat".to_owned(),
            user_handle_b64: "dXNlcjE".to_owned(),
            client_data_hash_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_owned(),
            algorithm: PasskeyAlgorithmDto::Es256,
            user_verified: true,
            group_path: Some("Passkeys".to_owned()),
        })
        .unwrap();
    assert_ne!(created.credential_id_b64, "");

    let listed = handle.passkey_list(Some("webauthn.io".to_owned())).unwrap();
    assert_eq!(listed.len(), 1);

    let assertion = handle
        .passkey_get_assertion(
            "webauthn.io".to_owned(),
            vec![created.credential_id_b64],
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_owned(),
            true,
        )
        .unwrap();
    assert_eq!(assertion.sign_count, 1);

    // Save + reopen round-trip
    let saved_bytes = handle.save().unwrap();
    let reopened = VaultHandle::open(saved_bytes, Some("master-123".to_owned()), None).unwrap();
    let tree = reopened.group_tree().unwrap();
    assert!(tree.children.iter().any(|g| g.name == "Redes"));
    assert!(tree.children.iter().any(|g| g.name == "Passkeys"));
}

/// Caminho usado pelo Android ao salvar: o arquivo mudou por fora, então mescla antes de gravar.
#[test]
fn merge_from_bytes_propagates_edits_and_deletions() {
    let new_entry = |title: &str| NewEntryDto {
        group_path: None,
        title: title.to_owned(),
        username: None,
        password: None,
        url: None,
        notes: None,
        tags: vec![],
        custom_fields: vec![],
    };

    let base = VaultHandle::create(Some("Sync".to_owned()), Some("pw".to_owned()), None).unwrap();
    let keep = base.add_entry(new_entry("Mantida")).unwrap();
    let gone = base.add_entry(new_entry("Apagada")).unwrap();
    let bytes = base.save().unwrap();

    // Duas cópias do mesmo cofre: "celular" (local) e "desktop" (arquivo que o Syncthing trouxe).
    let phone = VaultHandle::open(bytes.clone(), Some("pw".to_owned()), None).unwrap();
    let desktop = VaultHandle::open(bytes, Some("pw".to_owned()), None).unwrap();

    std::thread::sleep(std::time::Duration::from_millis(1100));
    desktop.delete_entry(gone, true).unwrap();
    desktop.add_entry(new_entry("Nova do desktop")).unwrap();
    let remote_bytes = desktop.save().unwrap();

    let report = phone
        .merge_from_bytes(remote_bytes.clone(), Some("pw".to_owned()), None)
        .unwrap();
    assert_eq!(report.added, 1);
    assert_eq!(report.deleted, 1);

    let titles: Vec<_> = phone
        .search(String::new())
        .unwrap()
        .into_iter()
        .map(|e| e.title)
        .collect();
    assert!(titles.contains(&"Mantida".to_owned()), "{titles:?}");
    assert!(titles.contains(&"Nova do desktop".to_owned()), "{titles:?}");
    assert!(!titles.contains(&"Apagada".to_owned()), "{titles:?}");
    assert!(phone.entry_details(keep).is_ok());

    // Idempotente: mesclar o mesmo arquivo de novo não muda nada.
    let again = phone
        .merge_from_bytes(remote_bytes, Some("pw".to_owned()), None)
        .unwrap();
    assert_eq!((again.added, again.updated, again.deleted, again.moved), (0, 0, 0, 0));

    // Chave diferente no remoto -> erro claro, nada é mesclado.
    let other = VaultHandle::create(Some("X".to_owned()), Some("outra".to_owned()), None).unwrap();
    assert!(matches!(
        phone.merge_from_bytes(other.save().unwrap(), Some("pw".to_owned()), None),
        Err(BkpError::WrongKey)
    ));
}

fn webdav_profile(server: &MockWebDav, name: &str) -> WebDavProfileDto {
    WebDavProfileDto {
        id: "perfil-android".to_owned(),
        url: server.url(name),
        username: USER.to_owned(),
        allow_insecure_http: false,
    }
}

/// Fluxo do Android com servidor: abrir, editar, sincronizar, cair a rede e voltar.
#[test]
fn webdav_open_sync_offline_and_resume() {
    let new_entry = |title: &str| NewEntryDto {
        group_path: None,
        title: title.to_owned(),
        username: None,
        password: None,
        url: None,
        notes: None,
        tags: vec![],
        custom_fields: vec![],
    };
    let server = MockWebDav::start();
    let seed = VaultHandle::create(Some("Nuvem".to_owned()), Some("pw".to_owned()), None).unwrap();
    seed.add_entry(new_entry("Base")).unwrap();
    server.put_direct("c.kdbx", seed.save().unwrap());
    let cache = std::env::temp_dir().join(format!("bkp-ffi-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    let cache = cache.to_string_lossy().into_owned();
    let profile = webdav_profile(&server, "c.kdbx");

    // Credenciais do servidor erradas / certas.
    assert!(matches!(
        test_webdav_connection(profile.clone(), "errada".to_owned()),
        Err(BkpError::AuthFailed)
    ));
    test_webdav_connection(profile.clone(), PASS.to_owned()).unwrap();
    assert!(matches!(
        test_webdav_connection(webdav_profile(&server, "nao-existe.kdbx"), PASS.to_owned()),
        Err(BkpError::NotFound { .. })
    ));

    // Abre online, edita e sobe.
    let h = VaultHandle::open_webdav(profile.clone(), PASS.to_owned(), cache.clone(), Some("pw".to_owned()), None).unwrap();
    assert!(h.is_remote() && !h.opened_offline());
    h.add_entry(new_entry("Criada no celular")).unwrap();
    assert_eq!(h.sync_remote(true).unwrap().status, SyncStatusDto::Pushed);
    assert!(!h.remote_needs_sync().unwrap());

    // Rede cai: edita e sincroniza => Offline com pendência.
    server.down.store(true, Ordering::SeqCst);
    h.add_entry(new_entry("Criada offline")).unwrap();
    assert_eq!(h.sync_remote(true).unwrap().status, SyncStatusDto::Offline);
    assert!(h.has_pending_changes());
    assert!(matches!(h.remote_needs_sync(), Err(BkpError::Network { .. })));
    h.lock();

    // Reabre sem rede: usa a cópia local, com a edição offline.
    let h2 = VaultHandle::open_webdav(profile.clone(), PASS.to_owned(), cache.clone(), Some("pw".to_owned()), None).unwrap();
    assert!(h2.opened_offline() && h2.has_pending_changes());

    // Rede volta: sincroniza e a edição offline chega ao servidor.
    server.down.store(false, Ordering::SeqCst);
    assert!(h2.remote_needs_sync().unwrap());
    assert_eq!(h2.sync_remote(false).unwrap().status, SyncStatusDto::Pushed);
    assert!(!h2.has_pending_changes());
    let remote = VaultHandle::open(server.get_direct("c.kdbx").unwrap(), Some("pw".to_owned()), None).unwrap();
    let titles: Vec<_> = remote.search(String::new()).unwrap().into_iter().map(|e| e.title).collect();
    assert!(titles.contains(&"Criada offline".to_owned()), "{titles:?}");

    // Vault local (não remoto) rejeita operações de servidor.
    let local = VaultHandle::create(None, Some("pw".to_owned()), None).unwrap();
    assert!(!local.is_remote());
    assert!(matches!(local.sync_remote(true), Err(BkpError::InvalidInput { .. })));
}
