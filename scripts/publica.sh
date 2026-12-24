#!/bin/bash
# Publica una versión de ConvertBOX en GitHub: scripts/publica.sh 1.0.1 "Qué hay de nuevo"
# Con --ensayo al final, deja los archivos en target/publicar y no sube nada.
set -euo pipefail
cd "$(dirname "$0")/.."
version="${1:-}"; notas="${2:-}"; repo="pamarod2006salamanca-eng/ConvertBOX"; clave="$HOME/.tauri/convertbox.key"
falla() { echo "✗ $1" >&2; exit 1; }

[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && -n "$notas" ]] || falla 'Uso: scripts/publica.sh 1.0.1 "Qué hay de nuevo"'
[ -f "$clave" ] || falla "Falta la clave de firma: $clave"
[ "$(git branch --show-current)" = main ] || falla "Hay que estar en la rama main."
[ -z "$(git status --porcelain)" ] || falla "Hay cambios sin guardar en Git."
! git rev-parse -q --verify "refs/tags/v$version" >/dev/null || falla "La versión $version ya existe."
gh auth status >/dev/null 2>&1 || falla "Entra antes en GitHub con: gh auth login"
[ "$(gh api user --jq .login)" = "${repo%%/*}" ] || falla "Esa no es la cuenta del repositorio. Cambia con: gh auth switch --user ${repo%%/*}"
git fetch -q origin main
git merge-base --is-ancestor origin/main HEAD || falla "En GitHub hay cambios que no están aquí. Tráelos antes con: git pull"
[ -d /opt/homebrew/opt/rustup/bin ] && export PATH="/opt/homebrew/opt/rustup/bin:$PATH"

# El número está en Cargo.toml; package.json lo repite.
sed -i '' "s/^version = \".*\"/version = \"$version\"/" Cargo.toml
npm version "$version" --no-git-tag-version --allow-same-version >/dev/null
cargo update --quiet --workspace --offline # apunta el número nuevo en Cargo.lock y nada más
npm ci --silent
python3 scripts/motores/motores.py
fuentes="target/publicar/$(python3 scripts/motores/motores.py --nombre-fuentes)"
[ -f "$fuentes" ] || python3 scripts/motores/motores.py --fuentes
python3 scripts/avisos.py # con las piezas de esta versión
cargo test --workspace --lib --bins

# Sin esto, el programa llevaría dentro las rutas de este Mac.
sep=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$PWD=convertbox${sep}--remap-path-prefix=$HOME=~"
export CFLAGS="-ffile-prefix-map=$HOME=~" CXXFLAGS="-ffile-prefix-map=$HOME=~"
export TAURI_SIGNING_PRIVATE_KEY="$clave" TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
CI=true npm run tauri build -- --bundles app,dmg --config '{"bundle":{"createUpdaterArtifacts":true}}'

# Sin -q: grep saldría al primer acierto, la tubería daría error y parecería que no hay nada.
rutas="$(strings -a target/release/ConvertBOX | grep -cF "$HOME" || true)"
[ "$rutas" = 0 ] || falla "El programa contiene rutas de este Mac."
! grep -rlF "$HOME" target/release/bundle/macos/ConvertBOX.app || falla "La app contiene rutas de este Mac."

sale="target/publicar/$version"; rm -rf "$sale"; mkdir -p "$sale"
# Con esta compresión ocupa un tercio menos. La abre cualquier macOS desde el 10.15.
hdiutil convert -quiet "target/release/bundle/dmg/ConvertBOX_${version}_aarch64.dmg" -format ULMO -o "$sale/ConvertBOX_${version}_aarch64.dmg"
cp target/release/bundle/macos/ConvertBOX.app.tar.gz "$sale/ConvertBOX_${version}_aarch64.app.tar.gz"
nota="$(cat scripts/nota-version.md)"
nota="${nota//\{VERSION\}/$version}"; nota="${nota//\{REPO\}/$repo}"; nota="${nota//\{NOVEDADES\}/$notas}"
printf '%s\n' "$nota" > "$sale/nota.md"
hdiutil verify -quiet "$sale/ConvertBOX_${version}_aarch64.dmg"
python3 - "$version" "$notas" "$repo" target/release/bundle/macos/ConvertBOX.app.tar.gz.sig > "$sale/latest.json" <<'PY'
import datetime, json, sys
version, notas, repo, firma = sys.argv[1:]
url = f"https://github.com/{repo}/releases/download/actualizador/ConvertBOX_{version}_aarch64.app.tar.gz"
print(json.dumps({
    "version": version,
    "notes": notas,
    "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "platforms": {"darwin-aarch64": {"signature": open(firma).read().strip(), "url": url}},
}, ensure_ascii=False, indent=2))
PY

[ "${3:-}" != --ensayo ] || { echo "✓ Ensayo listo en $sale"; exit 0; }

git add -A
git diff --cached --quiet || git commit -q -m "Versión $version"
git tag "v$version"
git push -q --atomic origin main "v$version" # o todo o nada
# El paquete para actualizar va aparte y antes: así la página de la versión solo enseña el instalador.
gh release view actualizador --repo "$repo" --json assets --jq '.assets[].name' | grep -qxF "$(basename "$fuentes")" ||
  gh release upload actualizador --repo "$repo" "$fuentes"
gh release upload actualizador --repo "$repo" --clobber "$sale/ConvertBOX_${version}_aarch64.app.tar.gz"
gh release create "v$version" --repo "$repo" --title "ConvertBOX $version" --notes-file "$sale/nota.md" \
  "$sale/ConvertBOX_${version}_aarch64.dmg#Instalador para Mac con chip Apple (M1 o posterior)" \
  "$sale/latest.json#No descargar: lo usa la app para actualizarse"
echo "✓ Publicada: https://github.com/$repo/releases/tag/v$version"
