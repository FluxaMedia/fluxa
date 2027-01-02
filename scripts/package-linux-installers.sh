#!/usr/bin/env bash
set -euo pipefail

app="${1:?app directory is required}"
version="${2:?version is required}"
dist="${3:?output directory is required}"
root="$(cd "$(dirname "$0")/.." && pwd)"
tools="$root/dist/tools"
mkdir -p "$tools"

nfpm_version=2.41.0
appimagetool_version=1.9.0

curl -fsSL "https://github.com/goreleaser/nfpm/releases/download/v${nfpm_version}/nfpm_${nfpm_version}_Linux_x86_64.tar.gz" | tar -xz -C "$tools" nfpm
curl -fsSL -o "$tools/appimagetool" "https://github.com/AppImage/appimagetool/releases/download/${appimagetool_version}/appimagetool-x86_64.AppImage"
chmod +x "$tools/appimagetool"

key="$root/packaging/linux/repo/fluxa.asc"
url="${FLUXA_PACKAGE_URL:-https://fluxa-packages.pages.dev}"
fill() {
    sed -e "s|\${FLUXA_VERSION}|$version|g" -e "s|\${FLUXA_APP_DIR}|$app|g" -e "s|\${FLUXA_PACKAGE_URL}|$url|g" -e "s|\${FLUXA_DATE}|$(date -u +%F)|g" "$1"
}
fill "$root/packaging/linux/com.fluxa.desktop.metainfo.xml" > "$tools/metainfo.xml"
: > "$tools/repo-contents.yaml"
if [[ -f "$key" ]]; then
    fill "$root/packaging/linux/repo/fluxa.sources" > "$tools/fluxa.sources"
    fill "$root/packaging/linux/repo/fluxa.repo" > "$tools/fluxa.repo"
    cat > "$tools/repo-contents.yaml" <<YAML
  - {src: $tools/fluxa.sources, dst: /etc/apt/sources.list.d/fluxa.sources, type: "config|noreplace", packager: deb}
  - {src: $key, dst: /usr/share/keyrings/fluxa.asc, packager: deb}
  - {src: $tools/fluxa.repo, dst: /etc/yum.repos.d/fluxa.repo, type: "config|noreplace", packager: rpm}
  - {src: $key, dst: /etc/pki/rpm-gpg/RPM-GPG-KEY-fluxa, packager: rpm}
YAML
fi
fill "$root/packaging/linux/nfpm.yaml" | sed -e "/^overrides:/e cat $tools/repo-contents.yaml" > "$tools/nfpm.yaml"
sed -i "s|\${FLUXA_METAINFO}|$tools/metainfo.xml|" "$tools/nfpm.yaml"
if [[ -n "${FLUXA_PACKAGE_SIGNING_KEY_FILE:-}" ]]; then
    printf 'rpm:\n  signature:\n    key_file: %s\n' "$FLUXA_PACKAGE_SIGNING_KEY_FILE" >> "$tools/nfpm.yaml"
fi
(cd "$root" && "$tools/nfpm" package --config "$tools/nfpm.yaml" --packager deb --target "$dist/fluxa-$version-linux-amd64.deb")
(cd "$root" && "$tools/nfpm" package --config "$tools/nfpm.yaml" --packager rpm --target "$dist/fluxa-$version-linux-x86_64.rpm")

appdir="$dist/Fluxa.AppDir"
rm -rf "$appdir"
mkdir -p "$appdir"
cp -a "$app" "$appdir/fluxa"
cp "$root/packaging/linux/fluxa.desktop" "$appdir/fluxa.desktop"
cp "$root/packaging/icons/fluxa.png" "$appdir/fluxa.png"
cat > "$appdir/AppRun" <<'RUN'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/fluxa/fluxa-desktop" "$@"
RUN
chmod +x "$appdir/AppRun"
ARCH=x86_64 "$tools/appimagetool" --appimage-extract-and-run "$appdir" "$dist/fluxa-$version-linux-x86_64.AppImage"
rm -rf "$appdir"
