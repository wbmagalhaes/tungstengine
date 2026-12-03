#!/usr/bin/env bash
set -euo pipefail

ENGINE="$(cd "$(dirname "$0")/.." && pwd)"

export PATH="$HOME/.cargo/bin:$PATH"

TARGET_DIR="target/wasm32-unknown-unknown/release"
OUT="dist"
CRATE="$(sed -n 's/^name = "\(.*\)"$/\1/p' Cargo.toml | head -1)"
LIB="${CRATE//-/_}"
TARBALL="${CRATE//_/-}-web.tar.gz"

manifest_value() {
  sed -n "s/^$1 = \"\(.*\)\"\$/\1/p" manifest.toml | head -1
}

TITLE="$(manifest_value title)"
ICON="$(manifest_value icon)"
ICON="${ICON:-🎮}"

BINDGEN_VERSION="$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | grep version | head -1 | cut -d'"' -f2)"
BINDGEN_ROOT="$HOME/.cargo/wasm-bindgen-$BINDGEN_VERSION"
if [ -x "$BINDGEN_ROOT/bin/wasm-bindgen" ]; then
  export PATH="$BINDGEN_ROOT/bin:$PATH"
fi
if ! command -v wasm-bindgen >/dev/null || [ "$(wasm-bindgen --version | cut -d' ' -f2)" != "$BINDGEN_VERSION" ]; then
  echo "wasm-bindgen $BINDGEN_VERSION not found. install with:" >&2
  echo "  cargo install wasm-bindgen-cli --version $BINDGEN_VERSION --locked --root $BINDGEN_ROOT" >&2
  exit 1
fi

rustup target add wasm32-unknown-unknown >/dev/null 2>&1 || true

echo "==> building wasm"
cargo build --release --lib --target wasm32-unknown-unknown ${CARGO_FLAGS:-}

echo "==> running wasm-bindgen"
rm -rf "$OUT"
mkdir -p "$OUT"
wasm-bindgen \
  --target web \
  --no-typescript \
  --remove-name-section \
  --remove-producers-section \
  --out-dir "$OUT" \
  "$TARGET_DIR/$LIB.wasm"

if command -v wasm-opt >/dev/null; then
  echo "==> optimizing with wasm-opt"
  wasm-opt -Oz -o "$OUT/${LIB}_bg.wasm" "$OUT/${LIB}_bg.wasm"
fi

# Content-hash the wasm and js so they can be cached forever; index.html stays
# unhashed and must be served no-cache, since it names the current hashes.
hash_of() {
  sha256sum "$1" | cut -c1-12
}

echo "==> fingerprinting"

WASM_RAW="$(stat -c %s "$OUT/${LIB}_bg.wasm")"
gzip -9 -n "$OUT/${LIB}_bg.wasm"
WASM_HASH="$(hash_of "$OUT/${LIB}_bg.wasm.gz")"
WASM_NAME="${LIB}_bg.${WASM_HASH}.wasm.gz"
mv "$OUT/${LIB}_bg.wasm.gz" "$OUT/$WASM_NAME"

if ! grep -q "${LIB}_bg.wasm" "$OUT/$LIB.js"; then
  echo "error: wasm reference not found in glue js; hashing would break the build" >&2
  exit 1
fi
sed -i "s/${LIB}_bg\.wasm/${WASM_NAME}/g" "$OUT/$LIB.js"

JS_HASH="$(hash_of "$OUT/$LIB.js")"
JS_NAME="${LIB}.${JS_HASH}.js"
mv "$OUT/$LIB.js" "$OUT/$JS_NAME"

echo "==> packing asset bundles"
BUNDLE_TMP="$OUT/.bundles"
BUNDLES="$(cargo run --release -q --manifest-path "$ENGINE/Cargo.toml" -p tungstengine-pack -- . "$BUNDLE_TMP")"
ASSET_LIST=""
RAW_LIST=""
PRELOAD_LIST=""
while read -r NAME MODE COUNT; do
  [ -n "$NAME" ] || continue
  RAW_LIST="$RAW_LIST $NAME=$(stat -c %s "$BUNDLE_TMP/$NAME.tar")"
  gzip -9 -n "$BUNDLE_TMP/$NAME.tar"
  BUNDLE_NAME="$NAME.$(hash_of "$BUNDLE_TMP/$NAME.tar.gz").tar.gz"
  mv "$BUNDLE_TMP/$NAME.tar.gz" "$OUT/$BUNDLE_NAME"
  BUNDLE_SIZE="$(stat -c %s "$OUT/$BUNDLE_NAME")"
  echo "  $NAME ($MODE, $COUNT files, $BUNDLE_SIZE bytes) -> $BUNDLE_NAME"
  ASSET_LIST="$ASSET_LIST $NAME=$BUNDLE_NAME@$BUNDLE_SIZE"
  if [ "$MODE" = preload ]; then
    PRELOAD_LIST="$PRELOAD_LIST $NAME"
  fi
done <<< "$BUNDLES"
rm -rf "$BUNDLE_TMP"

echo "==> writing index.html"
template() {
  if [ -f "web/$1" ]; then cat "web/$1"; else cat "$ENGINE/web/$1"; fi
}

CANVAS_ATTRS=""
if [ -n "$ASSET_LIST" ]; then
  CANVAS_ATTRS=" data-assets=\"${ASSET_LIST# }\" data-raw=\"${RAW_LIST# }\" data-preload=\"${PRELOAD_LIST# }\""
fi
GAME="<div id=\"loading\"><div class=\"bars\"><div class=\"step\"><span>Downloading...</span><div class=\"bar download\"><div class=\"fill\"></div></div></div><div class=\"step\"><span>Unpacking...</span><div class=\"bar unpack\"><div class=\"fill\"></div></div></div></div></div>
<canvas id=\"game\" tabindex=\"0\"$CANVAS_ATTRS></canvas>"
WRAPPER="$(template wrapper.html)"
WRAPPER="${WRAPPER//\{\{game\}\}/$GAME}"
STYLE="$(template style.css)"
PAGE="$(template index.html)"
PAGE="${PAGE//\{\{style\}\}/$STYLE}"
PAGE="${PAGE//\{\{wrapper\}\}/$WRAPPER}"
PAGE="${PAGE//\{\{js\}\}/$JS_NAME}"
PAGE="${PAGE//\{\{wasm\}\}/$WASM_NAME}"
PAGE="${PAGE//\{\{wasm_size\}\}/$(stat -c %s "$OUT/$WASM_NAME")}"
PAGE="${PAGE//\{\{wasm_raw\}\}/$WASM_RAW}"
PAGE="${PAGE//\{\{title\}\}/$TITLE}"
PAGE="${PAGE//\{\{icon\}\}/$ICON}"
printf '%s\n' "$PAGE" > "$OUT/index.html"

cp "$ENGINE/web/_headers" "$OUT/_headers"

echo "==> packaging $TARBALL"
rm -f "$TARBALL"
tar -czf "$TARBALL" -C "$OUT" .

echo
echo "dist/ ready:"
du -h "$OUT"/* | sed 's/^/  /'
echo "  $TARBALL ($(du -h "$TARBALL" | cut -f1))"
echo
echo "cache-control:"
echo "  index.html                  -> no-cache (must revalidate)"
echo "  *.js / *.gz                 -> immutable, max-age=31536000"
echo
echo "serve locally:  python3 -m http.server -d $OUT 8080"
