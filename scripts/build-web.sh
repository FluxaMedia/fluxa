#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

profile="${FLUXA_WEB_PROFILE:-release}"
out="${1:-dist-web/site}"
www=native/fluxa-web/www
cargo_flags=()
if [ "$profile" = release ]; then
  cargo_flags+=(--release)
  export CARGO_PROFILE_RELEASE_OPT_LEVEL=z
  export CARGO_PROFILE_RELEASE_LTO=fat
  export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
  export CARGO_PROFILE_RELEASE_STRIP=true
  export CARGO_PROFILE_RELEASE_DEBUG=false
fi

export RUSTFLAGS="${RUSTFLAGS:-} --cfg getrandom_backend=\"wasm_js\""
cargo build --manifest-path native/Cargo.toml -p fluxa-web --target wasm32-unknown-unknown "${cargo_flags[@]}"
target_dir="$(cargo metadata --manifest-path native/Cargo.toml --format-version 1 --no-deps | node -p 'JSON.parse(require("fs").readFileSync(0,"utf8")).target_directory')"
wasm-bindgen --target web --out-dir "$www/pkg" "$target_dir/wasm32-unknown-unknown/$profile/fluxa_web.wasm"

scripts/build-betterass-web.sh
npm ci --prefix native/fluxa-web --ignore-scripts --no-audit --no-fund

rm -rf "$out"
mkdir -p "$out"
cp -r "$www"/. "$out"/
cp native/fluxa-host/assets/launch.webp "$out"/
rm -f "$out/pkg/.gitignore" "$out/pkg/betterass.stamp"
mkdir -p "$out/vendor/licenses"
for package in native/fluxa-web/node_modules/{mediabunny,@mediabunny/*}; do
  cp "$package"/dist/bundles/*.min.mjs "$out/vendor/"
  cp "$package/LICENSE" "$out/vendor/$(basename "$package").LICENSE"
  [ ! -d "$package/licenses" ] || cp -r "$package/licenses"/. "$out/vendor/licenses"
done
mkdir -p "$out/fonts"
cp native/fluxa-ui/fonts/{manrope_regular,manrope_bold,noto_sans_arabic_*,noto_sans_hebrew_*,noto_sans_math_regular,twemoji_colr}.ttf "$out/fonts/"
version="$(cat "$out"/*.js "$out"/pkg/*.js "$out"/pkg/*.wasm "$out"/vendor/*.mjs | sha1sum | cut -c1-10)"
sed -i -E "s#from \"\./([a-z0-9_/]+\.js)\"#from \"./\1?v=$version\"#; s#await init\(\)#await init({ module_or_path: \"./pkg/fluxa_web_bg.wasm?v=$version\" })#" "$out"/*.js
sed -i -E "s#(\./vendor/[a-z0-9.-]+\.mjs)\"#\1?v=$version\"#" "$out/index.html"
sed -i -E "s#src=\"(main|studio)\.js\"#src=\"\1.js?v=$version\"#" "$out/index.html" "$out/studio.html"
version_name="${FLUXA_VERSION:-$(node -p "require('./package.json').version")}"
sed -i "s#__FLUXA_SENTRY_DSN__#${FLUXA_SENTRY_DSN:-}#; s#__FLUXA_VERSION__#$version_name#" "$out/crash.js"
cp "$out/index.html" "$out/404.html"
touch "$out/.nojekyll"
echo "built web site -> $out"
