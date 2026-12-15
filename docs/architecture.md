# Arquitetura do BetterKeePass

## Visão geral

O BetterKeePass separa estritamente o núcleo criptográfico e o gerenciamento de segredos (em Rust) da interface de usuário (Tauri v2 + React/HeroUI) e da extensão de navegador (WebExtension MV3).

## Stack

| Camada | Tecnologia |
|---|---|
| Core | Rust (edition 2024), workspace Cargo |
| KDBX | Crate `keepass` (`save_kdbx4`, `totp`, `challenge_response`) |
| Criptografia | RustCrypto (`aes`, `chacha20`, `argon2`, `sha2`, `hmac`, `p256`, `ed25519-dalek`), `zeroize`, `secrecy`, `memsec` |
| WebAuthn | `p256` (ES256) e `ed25519` (EdDSA), `coset` e `ciborium` |
| Desktop | Tauri v2 com isolation pattern e capabilities restritas |
| Frontend | React 19 + TypeScript + Vite, Tailwind CSS v4, HeroUI, Framer Motion, Lucide, TanStack Router/Query, Zustand |
| Extensão | WebExtension MV3 em TypeScript (WXT) |
| IPC extensão↔app | Native Messaging → `bkp-proxy` → socket local cifrado com Noise `XX` (`snow`) |
| Integrações de SO | Linux (`zbus`, `ashpd`, RemoteDesktop/libei, XTest), Windows (`windows`), macOS (`objc2`) |
| Build / QA | Nix flake (`crane`, `nixosModules`, `homeManagerModules`), `cargo-deny`, `cargo-audit`, `cargo-fuzz`, Vitest, Playwright |

## Estrutura do repositório

```text
BetterKeePass/
├─ flake.nix / flake.lock
├─ nix/                    # Derivação, módulos NixOS / Home Manager e testes em VM
├─ crates/
│  ├─ bkp-core/            # Modelo, abrir/salvar KDBX, busca, histórico, merge, gerador, TOTP
│  ├─ bkp-passkey/         # Autenticador WebAuthn (create/get, authData, COSE, signCount)
│  ├─ bkp-protocol/        # Mensagens extensão↔app (serde) + Noise
│  ├─ bkp-platform/        # Traits de plataforma (AutoType, QuickUnlock, SecretService, SshAgent)
│  ├─ bkp-proxy/           # Native messaging host
│  ├─ bkp-storage/         # Armazenamento (arquivo local, WebDAV), motor de sync e cache offline
│  ├─ bkp-ffi/             # Bindings UniFFI (Kotlin) usados pelo app Android
│  └─ bkp-cli/             # CLI (`bkp`, paridade com keepassxc-cli)
├─ apps/desktop/           # App Tauri v2 + React (Fase 2)
├─ apps/android/           # App Android (Kotlin/Compose) sobre o `bkp-ffi`
├─ extension/              # WebExtension MV3 (Fase 3)
├─ fuzz/                   # Alvos cargo-fuzz para o parser KDBX
└─ docs/                   # Arquitetura, modelo de ameaças, formato de passkeys, roadmap
```

## Sincronização e cofres em nuvem

Um único motor em Rust (`bkp-storage`) é usado pelo desktop (Tauri), pelo Android (UniFFI) e pela CLI (`bkp sync`).

- **`Storage`**: `revision()` (ETag ou mtime+tamanho), `read()`, `write_if_match()` (concorrência otimista: `If-Match`/`If-None-Match`, 412 vira `Conflict`) e listagem/leitura/arquivamento de cópias conflitantes. Backends: `LocalFile` (pasta local, inclusive gerida pelo Syncthing), `WebDav` (WebDAV/Nextcloud) e `Sftp` (`russh` + `russh-sftp`, Rust puro com `ring`; escrita por arquivo temporário + `posix-rename`; revisão por mtime em segundos + tamanho; chave do servidor confiada explicitamente).
- **`SyncEngine`**: ciclo idempotente — lê o remoto, abre com a mesma chave, `Vault::merge`, absorve `*.sync-conflict-*` / "conflicted copy" (renomeados para `.merged`) e grava com `write_if_match`; se o remoto mudou no meio, repete (até 5 vezes). Antes de sobrescrever, guarda backups com rotação.
- **Merge** (`bkp-core::merge`): usa o merge do `keepass` (exclusões via `deleted_objects`, grupos, movimentações, histórico das duas pontas); cofres sem raiz em comum caem em um merge por UUID.
- **Cache offline** (`OfflineCache`): cópia `.kdbx` (já cifrada) + `state.json` com a última revisão e o sinal `dirty`. Sem rede, o cofre abre do cache; as edições ficam marcadas e são enviadas na reconexão.
- **Gatilhos**: ao abrir, após salvar, polling (desktop: arquivo a cada 3 s, remoto a cada ~30 s) e botão "Sincronizar". No Android: ao salvar, ao voltar ao app e pelo botão; cópias do Syncthing via pasta SAF escolhida pelo usuário. Cofres remotos usam o URI sintético `bkp-remote://<perfil>`.
- **Credenciais do servidor**: desktop no cofre de segredos do SO (`keyring`); Android cifradas com chave AES-GCM do Keystore (`ServerSecretCipher`). Nunca ficam na configuração em texto claro.
- **CLI**: `bkp sync <cofre>` absorve conflitos locais; `bkp sync <cofre> --url <https://…/Cofre.kdbx> --username <u>` mescla com o servidor (senha em `BKP_WEBDAV_PASSWORD` ou prompt); `--sftp sftp://usuario@host[:porta]/caminho/Cofre.kdbx` faz o mesmo por SFTP (`--identity` para chave, `--host-key SHA256:…` para fixar a chave do servidor; sem ele, pergunta na primeira vez).

### Sync controlado (mesmo arquivo, dispositivos visíveis)

O `.kdbx` no armazenamento do usuário continua sendo a fonte da verdade; não há servidor do BetterKeePass.

- **Identidade do cofre**: `Vault::vault_id()` é o UUID do grupo raiz, igual em todas as cópias do mesmo cofre. O perfil remoto guarda o id na primeira abertura (`RemoteProfile.vault_id`) e `SyncEngine::expect_vault` o confere; se o remoto ou uma cópia conflitante for de outro cofre, o ciclo falha com `StorageError::VaultMismatch` (FFI: `BkpError.VaultMismatch`) em vez de mesclar. `reset_remote_vault_id` (desktop) aceita um cofre diferente de propósito.
- **Registro de dispositivos** (`bkp-core::devices`): cada instalação grava `BetterKeePass.Device.<id>` em `Meta.CustomData` (nome, plataforma, versão, último sync). O crate `keepass` não mescla o `CustomData` do `Meta`, então `Vault::merge` une essas chaves por `last_modification_time`; "esquecer" grava uma lápide. Esquecer só tira da lista: para cortar o acesso, troque a senha mestra. O motor registra o dispositivo quando já vai gravar e a cada 12 h (heartbeat); um ciclo `UpToDate` não grava.
- **Estado** (`SyncEngine::state()` → `SyncState`): último sucesso, pendência offline, último erro e status. Desktop: comando `get_sync_overview`, indicador na barra lateral e aba "Sincronização e dispositivos" em Configurações. FFI: `configure_sync`, `vault_id`, `sync_state`, `list_devices`, `register_device`, `forget_device`.

SFTP está disponível no desktop (perfil + confiança na chave do servidor + senha ou arquivo de chave, segredo no keyring), no Android (`VaultHandle.openSftp`; senha e chave privada cifradas pelo Keystore) e na CLI.

Pendente: UI de dispositivos/estado no Android, polling em segundo plano no Android (WorkManager + `refresh_cache_raw`), pareamento por QR/código e criação de cofre direto no servidor (ver `roadmap.md`).
