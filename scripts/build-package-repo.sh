#!/usr/bin/env bash
set -euo pipefail

version="${1:?version is required}"
version="${version#v}"
assets="$(realpath "${2:?release asset directory is required}")"
out="${3:?output directory is required}"
root="$(cd "$(dirname "$0")/.." && pwd)"
downloads="${FLUXA_DOWNLOAD_URL:-https://github.com/FluxaMedia/fluxa/releases/download}"
key="$root/packaging/linux/repo/fluxa.asc"

[[ -f "$key" ]] || { echo "$key is missing" >&2; exit 1; }

rm -rf "$out"
mkdir -p "$out/apt/pool/v$version" "$out/rpm/pool/v$version"
out="$(realpath "$out")"
cp "$assets/fluxa-$version-linux-amd64.deb" "$out/apt/pool/v$version/"
cp "$assets/fluxa-$version-linux-x86_64.rpm" "$out/rpm/pool/v$version/"

(
    cd "$out/apt"
    apt-ftparchive packages pool > Packages
    gzip -9kn Packages
    apt-ftparchive -o APT::FTPArchive::Release::Origin=Fluxa -o APT::FTPArchive::Release::Label=Fluxa release . > ../Release
    mv ../Release Release
    gpg --batch --yes --clearsign -o InRelease Release
    gpg --batch --yes --armor --detach-sign -o Release.gpg Release
)
createrepo_c "$out/rpm"
gpg --batch --yes --armor --detach-sign "$out/rpm/repodata/repomd.xml"

rm -rf "$out/apt/pool" "$out/rpm/pool"
cp "$key" "$out/fluxa.asc"
cat > "$out/_redirects" <<REDIRECTS
/apt/pool/:tag/:file $downloads/:tag/:file 302
/rpm/pool/:tag/:file $downloads/:tag/:file 302
REDIRECTS
