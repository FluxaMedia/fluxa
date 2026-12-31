#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="${1:-$(node -p "require('$root/package.json').version")}"
version="${version#v}"
sdk="${WEBOS_SDK:-$HOME/.cache/webos-toolchain/sdk/arm-webos-linux-gnueabi_sdk-buildroot}"
dotnet="${DOTNET_ROOT:-$HOME/.dotnet}/dotnet"
src="$root/native/fluxa-tizen/package"
app="$root/dist-web/tizen-native-app"
out="$root/dist-web/fluxa-$version-tizen-armv7.tpk"
update="${out%.tpk}.tar.gz"

"$root/scripts/build-tizen-native.sh"
profile=release
[[ "${TIZEN_BUILD:-ship}" == debug ]] && profile=debug
target="$(cargo metadata --manifest-path "$root/native/Cargo.toml" --no-deps --format-version 1 | node -p "JSON.parse(require('fs').readFileSync(0)).target_directory")"

rm -rf "$app" "$out" "$update"
libmpv="${TIZEN_LIBMPV:-$HOME/projects-i-made/mpv-fork/tizen-build/out/libmpv.so}"
mkdir -p "$app/native" "$app/shared/res"
install -m 755 "$libmpv" "$app/native/libmpv.so"
install -m 755 "$target/armv7-unknown-linux-gnueabi/$profile/libfluxa.so" "$app/native/libfluxa.so"
if [[ -n "${SENTRY_AUTH_TOKEN:-}" ]]; then
    SENTRY_ORG=fluxamedia SENTRY_PROJECT=rust npx --yes @sentry/cli@2 debug-files upload "$app/native/libfluxa.so"
fi
"$sdk/bin/arm-linux-strip" "$app/native/libfluxa.so"
tar -C "$app/native" -czf "$update" libfluxa.so libmpv.so
cp "$src/FluxaTv.csproj" "$src"/*.cs "$app/"
cp "$src/icon.png" "$app/shared/res/"
sed "s/__VERSION__/$version/" "$src/tizen-manifest.xml" > "$app/tizen-manifest.xml"
DOTNET_CLI_TELEMETRY_OPTOUT=1 "$dotnet" build "$app/FluxaTv.csproj" -c Release -p:Version="$version" \
    -p:TvTests="$([[ "${FLUXA_TV_TESTS:-0}" == 1 ]] && echo true || echo false)" -nologo -v:q
cp "$(find "$app/bin/Release" -name '*.tpk' | head -1)" "$out"
ls -l "$out" "$update"
