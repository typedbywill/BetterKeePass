#!/usr/bin/env bash
# Prepara uma release LOCAL: atualiza versão, faz commit e cria a tag.
# Não envia nada ao GitHub. Para publicar: pnpm run publish
#
# Uso: pnpm run release -- 0.2.0
set -euo pipefail
cd "$(dirname "$0")/.."

V="${1:?uso: pnpm run release -- X.Y.Z}"
[[ "$V" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Versão deve ser X.Y.Z" >&2; exit 1; }
TAG="v$V"

if [ -n "$(git status --porcelain)" ]; then
  echo "Há alterações não commitadas. Faça commit ou stash antes de criar a release." >&2
  exit 1
fi
if git rev-parse "$TAG" >/dev/null 2>&1; then
  echo "A tag $TAG já existe." >&2
  exit 1
fi

scripts/set-version.sh "$V"
cargo update -w --quiet || true
cargo check --workspace --quiet

git add -A
if git diff --cached --quiet; then
  echo "Versão já está em $V; nenhum commit necessário."
else
  git commit -m "chore: release $TAG" -m "Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>"
fi
git tag -a "$TAG" -m "BetterKeePass $TAG"

echo
echo "Release $TAG preparada localmente (commit + tag)."
echo "Para enviar e disparar o workflow de release: pnpm run publish"
