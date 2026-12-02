#!/usr/bin/env bash
# Uso: scripts/set-version.sh 0.2.0
# Atualiza a versão em todos os componentes (Cargo, Tauri, extensão, Android).
set -euo pipefail
V="${1:?uso: $0 X.Y.Z}"
[[ "$V" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] || { echo "versão deve ser X.Y.Z" >&2; exit 1; }
CODE=$(( BASH_REMATCH[1] * 10000 + BASH_REMATCH[2] * 100 + BASH_REMATCH[3] ))
cd "$(dirname "$0")/.."

# Workspace Rust (versão herdada + dependências internas)
sed -i -E '0,/^version = "[^"]+"/s//version = "'"$V"'"/' Cargo.toml
sed -i -E 's/(bkp-[a-z]+ = \{ path = "[^"]+", version = ")[^"]+"/\1'"$V"'"/' Cargo.toml
sed -i -E '0,/^version = "[^"]+"/s//version = "'"$V"'"/' apps/desktop/src-tauri/Cargo.toml
# Tauri, extensão, desktop frontend
sed -i -E '0,/"version": "[^"]+"/s//"version": "'"$V"'"/' apps/desktop/src-tauri/tauri.conf.json
sed -i -E '0,/"version": "[^"]+"/s//"version": "'"$V"'"/' extension/package.json apps/desktop/package.json
sed -i -E "s/(version: ')[^']+'/\1$V'/" extension/wxt.config.ts
# Android
sed -i -E 's/(\?: )[0-9]+( *$)/\1'"$CODE"'/; s/(\?: ")[0-9.]+"/\1'"$V"'"/' apps/android/app/build.gradle.kts

echo "Versão $V (Android versionCode $CODE). Revise com 'git diff' e rode 'cargo update -w' / 'cargo check'."
