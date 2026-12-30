#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
revision=1ceaf72
fribidi=1.0.18
fribidi_sha256=1de5e8073d035388b71d0b2d452b1da1f8caeea8a7702997b401fe1b6250727f

glue="$root/native/fluxa-web/ass"
out="$root/native/fluxa-web/www/pkg"
work="${FLUXA_BETTERASS_DIR:-$HOME/.cache/fluxa/betterass-web}"
stamp="$(cat "$glue"/*.c "${BASH_SOURCE[0]}" | sha256sum | cut -d' ' -f1)"
if [ -f "$out/betterass.wasm" ] && [ "$(cat "$out/betterass.stamp" 2>/dev/null)" = "$stamp" ]; then
  exit 0
fi

if ! command -v emcc >/dev/null; then
  echo "emcc not found: install Emscripten to build the ASS subtitle renderer" >&2
  exit 1
fi

mkdir -p "$work" "$out"
cd "$work"

if [ ! -f "fribidi-$fribidi/wasm/lib/libfribidi.a" ]; then
  curl -fsSLO "https://github.com/fribidi/fribidi/releases/download/v$fribidi/fribidi-$fribidi.tar.xz"
  echo "$fribidi_sha256  fribidi-$fribidi.tar.xz" | sha256sum -c -
  rm -rf "fribidi-$fribidi"
  tar xf "fribidi-$fribidi.tar.xz"
  (
    cd "fribidi-$fribidi"
    CFLAGS="-O3 -msimd128" emconfigure ./configure --host=wasm32-unknown-emscripten \
      --disable-shared --enable-static --prefix="$PWD/wasm"
    emmake make -C lib install
  )
fi

[ -d source ] || git clone https://github.com/KhooLy/betterass source
git -C source cat-file -e "$revision^{commit}" 2>/dev/null || git -C source fetch origin
git -C source checkout -q "$revision"

sources=()
for name in eval font index layout letter library map mask mosaic num outline path pool program \
  raster render sheet sketch spare stamp sys tiles track; do
  sources+=("source/src/$name.c")
done

emcc -std=gnu11 -O3 -flto -msimd128 -D_GNU_SOURCE -fno-math-errno -fno-trapping-math \
  -Isource/src -Isource/include -Isource/include/ass "-Ifribidi-$fribidi/wasm/include/fribidi" \
  --use-port=freetype --use-port=harfbuzz --use-port=zlib \
  "${sources[@]}" "$glue/sysfont_web.c" "$glue/stage.c" \
  "fribidi-$fribidi/wasm/lib/libfribidi.a" \
  -sMODULARIZE -sEXPORT_ES6 -sENVIRONMENT=worker -sFORCE_FILESYSTEM \
  -sALLOW_MEMORY_GROWTH -sMAXIMUM_MEMORY=1GB -sSTACK_SIZE=2MB \
  -sEXPORTED_FUNCTIONS=_malloc,_free -sEXPORTED_RUNTIME_METHODS=FS,HEAPU8,HEAP32 \
  -o "$out/betterass.js"
echo "$stamp" > "$out/betterass.stamp"
echo "built betterass -> $out"
