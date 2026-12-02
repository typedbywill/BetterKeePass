#!/usr/bin/env bash
# Envia o commit de release e a tag mais recente para o GitHub.
# Isso dispara .github/workflows/release.yml, que gera os artefatos
# (CLI, desktop, Android, extensão) em um rascunho de GitHub Release.
set -euo pipefail
cd "$(dirname "$0")/.."

TAG="$(git describe --tags --abbrev=0 2>/dev/null || true)"
[ -n "$TAG" ] || { echo "Nenhuma tag encontrada. Rode: pnpm run release -- X.Y.Z" >&2; exit 1; }
BRANCH="$(git branch --show-current)"
[ "$BRANCH" = "main" ] || { echo "Você está em '$BRANCH', não em main. Abortado." >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo "Há alterações não commitadas. Abortado." >&2; exit 1; }

echo "Vai enviar: branch main + tag $TAG"
echo "Isso dispara o build público de release no GitHub."
read -r -p "Confirmar? [digite 'sim'] " ans
[ "$ans" = "sim" ] || { echo "Cancelado."; exit 1; }

git push origin main
git push origin "$TAG"
echo "Enviado. Acompanhe em: https://github.com/typedbywill/BetterKeePass/actions"
echo "Depois de concluir, revise o rascunho do release em https://github.com/typedbywill/BetterKeePass/releases"
