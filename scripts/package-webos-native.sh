#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
sdk="${WEBOS_SDK:-$HOME/.cache/webos-toolchain/sdk/arm-webos-linux-gnueabi_sdk-buildroot}"
version="${1:-$(node -p "require('$root/package.json').version")}"
version="${version#v}"
id=com.fluxa.native
src="$root/native/fluxa-webos/package"
target_dir=$(cargo metadata --manifest-path "$root/native/Cargo.toml" --no-deps --format-version 1 |
  node -p "JSON.parse(require('fs').readFileSync(0, 'utf8')).target_directory")
bin="$target_dir/armv7-unknown-linux-gnueabi/release/fluxa-webos"
out="$root/dist-web"
work="${TMPDIR:-$HOME/.cache/claude-tmp}/fluxa-ipk"

libmpv="${FLUXA_WEBOS_LIBMPV:-$HOME/projects-i-made/mpv-fork/webos-build/out/libmpv.so}"
[ -f "$libmpv" ] || {
  echo "webOS libmpv not found at $libmpv (build it with ci/webos/build.sh in the mpv fork, or set FLUXA_WEBOS_LIBMPV)" >&2
  exit 1
}
"$root/scripts/build-webos-native.sh" --bin fluxa-webos

rm -rf "$work"
app="$work/data/usr/palm/applications/$id"
mkdir -p "$app" "$work/data/usr/palm/packages/$id" "$work/control" "$out"
install -m 755 "$bin" "$app/fluxa-webos"
"$sdk/bin/arm-linux-strip" "$app/fluxa-webos"
install -m 755 "$libmpv" "$app/libmpv.so"
cp "$src/icon.png" "$src/largeIcon.png" "$app/"
node -e "
const fs = require('fs');
const info = JSON.parse(fs.readFileSync('$src/appinfo.json', 'utf8'));
info.version = process.argv[1];
fs.writeFileSync('$app/appinfo.json', JSON.stringify(info, null, 2) + '\n');
fs.writeFileSync('$work/data/usr/palm/packages/$id/packageinfo.json', JSON.stringify({ app: '$id', id: '$id', version: process.argv[1] }) + '\n');
" "$version"

size=$(du -sk "$work/data" | cut -f1)
cat > "$work/control/control" <<CONTROL
Package: $id
Version: $version
Section: misc
Priority: optional
Architecture: arm
Installed-Size: $size
Maintainer: Fluxa <noreply@fluxa.app>
Description: Fluxa
webOS-Package-Format-Version: 2
webOS-Packager-Version: 1.0.0
CONTROL

ipk="$out/fluxa-$version-webos-native.ipk"
rm -f "$ipk"
echo 2.0 > "$work/debian-binary"
tar --owner=0 --group=0 -C "$work/control" -czf "$work/control.tar.gz" control
tar --owner=0 --group=0 -C "$work/data" -czf "$work/data.tar.gz" usr
main=$(node -p "require('$app/appinfo.json').main")
[ "$main" = fluxa-webos ] || { echo "appinfo main is '$main', expected fluxa-webos" >&2; exit 1; }
tar -tvzf "$work/data.tar.gz" | grep -E '^-rwx.* usr/palm/applications/'"$id"'/fluxa-webos$' >/dev/null ||
  { echo "fluxa-webos is not executable inside the ipk" >&2; exit 1; }
node -e "
const fs = require('fs');
const [dir, ipk] = process.argv.slice(1);
const now = String(Math.floor(Date.now() / 1000));
const parts = [Buffer.from('!<arch>\\n')];
for (const name of ['debian-binary', 'control.tar.gz', 'data.tar.gz']) {
  const body = fs.readFileSync(dir + '/' + name);
  const fields = [[name, 16], [now, 12], ['0', 6], ['0', 6], ['100644', 8], [String(body.length), 10]];
  parts.push(Buffer.from(fields.map(([value, width]) => value.padEnd(width)).join('') + '\\x60\\n'), body);
  if (body.length % 2) parts.push(Buffer.from('\\n'));
}
fs.writeFileSync(ipk, Buffer.concat(parts));
" "$work" "$ipk"
rm -rf "$work"
echo "packaged -> $ipk"
