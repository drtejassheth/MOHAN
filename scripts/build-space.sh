#!/bin/sh
# Assemble the Hugging Face Space (the full MOHAN web app, static — like RADHA) into a folder:
#   sh scripts/build-space.sh /path/to/space-repo
# The screens and MOHAN's server are compiled to WebAssembly together; the database is PGlite (PostgreSQL
# for the browser), stored in the visitor's browser. No server is needed.
# Needs once: rustup target add wasm32-unknown-unknown
#             cargo install wasm-bindgen-cli --version <same as wasm-bindgen in Cargo.lock> --locked
#             npm (to fetch PGlite)
# The Docker variant (server + PostgreSQL in a container; needs Hugging Face PRO) is in space/docker/.
set -e
OUT="${1:?usage: build-space.sh OUTPUT_DIR}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PGLITE_VERSION=0.5.16
cd "$ROOT"
cargo build --profile web -p mohan-desktop --target wasm32-unknown-unknown
mkdir -p "$OUT"
rm -rf "${OUT:?}/pglite" "${OUT:?}/snippets" "$OUT"/mohan-desktop*
wasm-bindgen --target web --no-typescript --out-dir "$OUT" target/wasm32-unknown-unknown/web/mohan-desktop.wasm
cp space/index.html space/README.md "$OUT/"

# PGlite: only what a browser loads (no Node-only files, source maps or optional extensions).
TMP="$(mktemp -d)"
(cd "$TMP" && npm pack "@electric-sql/pglite@$PGLITE_VERSION" --silent >/dev/null && tar -xzf ./*.tgz)
D="$TMP/package/dist"
mkdir -p "$OUT/pglite/fs"
cp "$D"/index.js "$D"/chunk-*.js "$D"/pglite.wasm "$D"/pglite.data "$D"/initdb.wasm "$OUT/pglite/"
for f in base memfs2opfs opfs-ahp; do cp "$D/fs/$f.js" "$OUT/pglite/fs/"; done
cp "$TMP/package/LICENSE" "$OUT/pglite/LICENSE" 2>/dev/null || true
rm -rf "$TMP"
echo "Space files written to $OUT"
