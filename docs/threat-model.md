# Modelo de Ameaças (Threat Model)

## Ativos protegidos

1. **Chave mestra e material de derivação** (senha mestra, keyfile, resposta HMAC-SHA1).
2. **Segredos armazenados no cofre `.kdbx`** (senhas, sementes TOTP, chaves privadas de passkeys `KPEX_PASSKEY_PRIVATE_KEY_PEM`, chaves SSH, anexos).
3. **Integridade do cofre** contra corrupção acidental ou adulteração silenciosa.
4. **Sessões de autenticação** entre navegador/extensão e o aplicativo desktop.
5. **Credenciais do servidor de sincronização** (usuário/senha WebDAV ou senha de aplicativo do Nextcloud).

## Adversários considerados

- **Atacante com acesso ao disco em repouso:** lê `.kdbx` e configurações locais. Mitigado por KDBX 4.x (Argon2id/Argon2d + AES-256 ou ChaCha20 + HMAC-SHA256) e escrita atômica.
- **Conteúdo web malicioso / XSS na UI ou página visitada:** tenta extrair segredos via WebView ou APIs de navegador.
- **Processo local não privilegiado (mesmo usuário ou outro usuário):** tenta inspecionar memória, dumps de processo, área de transferência ou socket IPC local.
- **Servidor/rede de sincronização hostil ou curioso:** lê, atrasa, repete ou substitui o `.kdbx` remoto; faz *downgrade* para `http://`.
- **Extensão comprometida ou página falsificando origem (RP ID):** tenta obter credenciais ou assinar desafios WebAuthn sem consentimento.

## Fronteiras de confiança e mitigações

1. **Segredos permanecem no processo Rust (`bkp-core`):**
   A interface web (WebView Tauri) recebe apenas metadados (`EntrySummary`: UUID, título, usuário, URL, tags, caminho de grupo). Senhas, TOTP e chaves privadas de passkey não são serializados para o JS, exceto sob comando explícito de revelação temporária. A cópia para a área de transferência acontece inteiramente no backend Rust.
2. **Endurecimento do WebView (Tauri v2):**
   Uso do *isolation pattern*, CSP estrita (`default-src 'self'`), ausência de conteúdo remoto, sem permissões de `shell` ou `fs` expostas ao frontend, e *capabilities* mínimas por janela.
3. **Proteção de memória:**
   Tipos sensíveis envolvidos com `secrecy::SecretString` / `SecretBox` e `zeroize::ZeroizeOnDrop`. Buffers de chave mestra recebem `mlock` (`memsec`) e *core dumps* são desativados (`PR_SET_DUMPABLE=0` no Linux / `SetProcessMitigationPolicy` no Windows).
4. **Bloqueio automático e área de transferência:**
   Auto-lock por inatividade, suspensão do sistema e bloqueio de tela (via D-Bus `logind` e eventos nativos do SO). Área de transferência recebe hints de exclusão de histórico (`x-kde-passwordManagerHint`, `ExcludeClipboardContentFromMonitorProcessing`, `org.nspasteboard.ConcealedType`) e é limpa após N segundos.
5. **IPC extensão ↔ aplicativo (`bkp-proxy` + Noise):**
   Comunicação via Native Messaging até `bkp-proxy` e socket local (Unix socket com permissões `0600` / named pipe com ACL do usuário), cifrada com Noise `XX` (`snow`). Pareamento exige confirmação explícita por código exibido no app desktop e pode ser revogado por navegador em Configurações.
6. **Validação de origem WebAuthn / Passkeys:**
   O app exibe o RP ID e exige verificação do usuário antes de criar ou assinar uma credencial, validando correspondência de origem antes de liberar asserções.
7. **Fuzzing e cadeia de suprimentos:**
   Fuzzing contínuo (`cargo-fuzz`) sobre o parser KDBX, auditoria de dependências com `cargo-deny` e `cargo-audit`, builds reprodutíveis via Nix e releases assinadas com SBOM.
8. **Sincronização e armazenamento remoto:**
   - O servidor só vê o `.kdbx` já cifrado; a chave mestra nunca sai do dispositivo. Um servidor malicioso pode apagar, reverter ou corromper o arquivo (disponibilidade/integridade), mas não ler segredos. Por isso há backups com rotação antes de cada sobrescrita remota e cache offline local.
   - Merge exige a mesma chave composta; remoto com chave diferente falha com erro claro, sem mesclar.
   - Transporte: `https://` obrigatório; `http://` só em loopback ou com opção explícita do usuário (a senha trafega em claro). Redirecionamentos não são seguidos (evita vazar `Authorization` a outro host). 401/403 não são tratados como "offline".
   - Credenciais do servidor ficam no cofre de segredos do SO (desktop) ou cifradas pelo Keystore do Android, sem exigir biometria: sozinhas não abrem o cofre. Se a chave do Keystore for perdida, o perfil precisa ser refeito.
   - O cache offline é o `.kdbx` cifrado (mesma proteção do arquivo original); fica no diretório de dados do app.
   - Cópias conflitantes (`*.sync-conflict-*`) só são absorvidas se abrirem com a mesma chave; depois são renomeadas para `.merged`, não apagadas.
   - SFTP: a chave do servidor só é aceita depois de confiada explicitamente (impressão digital SHA-256 mostrada ao usuário, como TOFU); nenhuma credencial é enviada antes disso. Se a chave mudar, a conexão é recusada (`HostKeyChanged`) e o usuário deve investigar, não "aceitar de novo" automaticamente. Chaves privadas SSH são tratadas como segredo: no desktop o arquivo da chave fica onde o usuário o mantém (só o caminho é salvo; a senha da chave vai ao cofre de segredos do SO); no Android o conteúdo da chave é copiado e cifrado pelo Keystore, como as senhas de servidor.
   - Limitações conhecidas (SFTP): SFTP não tem escrita condicional; há uma janela mínima entre conferir o mtime (resolução de 1 s) e renomear, e edições de mesmo tamanho dentro do mesmo segundo podem passar despercebidas. O motor de sync repete o ciclo e o cofre de qualquer forma é mesclado, não sobrescrito às cegas, mas a janela existe.
   - Limitações conhecidas: sem fixação de certificado nem certificados autoassinados; servidores sem ETag usam `Last-Modified` (janela pequena de corrida); sessão por PIN é recusada para cofres remotos no desktop.

## Fora de escopo

- Atacante com privilégios de `root`/administrador ou controle físico do kernel enquanto o cofre está desbloqueado na memória.
- Keyloggers de hardware ou firmware comprometido fora do controle do SO.
