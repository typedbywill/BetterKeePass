# Como lançar uma release

Uma tag `vX.Y.Z` dispara [.github/workflows/release.yml](../.github/workflows/release.yml), que gera:

| Artefato | Origem |
|---|---|
| `bkp` + `bkp-proxy` (Linux, Windows, macOS arm64/x64) | job `cli` |
| Desktop: AppImage, deb, rpm, msi/exe, dmg | job `desktop` (tauri-action) |
| Android: `.apk` e `.aab` assinados | job `android` |
| Extensão: zips Chrome e Firefox | job `extension` |
| `SHA256SUMS` | job `publish` |

Tudo vai para um **GitHub Release em rascunho**. Revise e publique manualmente.

## Passo a passo

```bash
scripts/set-version.sh 0.2.0     # atualiza Cargo, Tauri, extensão e Android
cargo update -w                  # atualiza Cargo.lock (e apps/desktop/src-tauri/Cargo.lock)
git commit -am "chore: release v0.2.0"
git tag v0.2.0 && git push origin main v0.2.0
```

O job `prepare` falha se o `Cargo.toml` não estiver na versão da tag.

## Secrets necessários (Settings → Secrets → Actions)

**Android (obrigatório para release assinada):**

```bash
keytool -genkeypair -v -keystore release.jks -alias betterkeepass \
  -keyalg RSA -keysize 4096 -validity 10000
base64 -w0 release.jks   # valor de ANDROID_KEYSTORE_B64
```

`ANDROID_KEYSTORE_B64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`.
Guarde `release.jks` em local seguro e com backup: sem ela não há como publicar atualizações.
Localmente, crie `apps/android/keystore.properties` (ignorado pelo git) com `storeFile`, `storePassword`, `keyAlias`, `keyPassword`.

**macOS (opcional, evita o aviso do Gatekeeper):** `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`,
`APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`.

Sem os secrets, os builds saem sem assinatura (o workflow avisa).

## Lojas (manual, após publicar o release)

- **Play Store:** envie o `.aab`.
- **Chrome Web Store / Firefox AMO:** envie os zips da extensão (o Firefox também pede o código-fonte).
- **F-Droid:** abra um merge request no fdroiddata apontando para a tag.
