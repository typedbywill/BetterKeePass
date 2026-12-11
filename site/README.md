# Site BetterKeePass

Requer Node.js 22.23.4 ou mais recente e pnpm 10. Em `site/`:

```sh
pnpm install --frozen-lockfile
ASTRO_TELEMETRY_DISABLED=1 pnpm dev
```

Para gerar o site localmente sem consultar o GitHub:

```sh
ASTRO_TELEMETRY_DISABLED=1 RELEASE_FIXTURE=src/lib/__fixtures__/release-complete.json pnpm build
```

Sem `RELEASE_FIXTURE`, o build consulta o release no GitHub; `GITHUB_TOKEN` é opcional. Use `ALLOW_INCOMPLETE_RELEASE=1` para aceitar um release com arquivos ausentes.

Para regenerar as capturas, instale as dependências do desktop e, em `site/`, execute `CHROME_PATH=/caminho/para/chrome node scripts/capture.mjs`. Para gerar as imagens sociais, execute `CHROME_PATH=/caminho/para/chrome node scripts/og.mjs`. Sem `CHROME_PATH`, os scripts procuram o Chrome instalado.

No repositório GitHub, habilite Pages com **Source = GitHub Actions**. Para o deploy automático ao publicar um release, libere também a tag `v*` em Settings → Environments → github-pages → Deployment branches and tags: por padrão só a `main` pode publicar.
