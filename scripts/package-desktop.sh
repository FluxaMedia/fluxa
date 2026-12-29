#!/usr/bin/env bash
set -euo pipefail

version="${1:?version is required}"
version="${version#v}"
root="$(cd "$(dirname "$0")/.." && pwd)"
native="$root/native"
mpv_lib="${FLUXA_LIBMPV_DIR:-$native/fluxa-mpv/lib}"
dist="$root/dist"
stage="$root/dist/stage"

case "$(uname -s)" in
    Linux*) os=linux ;;
    Darwin*) os=macos ;;
    MINGW*|MSYS*|CYGWIN*) os=windows ;;
    *) echo "unsupported host $(uname -s)" >&2; exit 1 ;;
esac
target="${FLUXA_DESKTOP_TARGET:-}"
machine="${target%%-*}"
arch="$(echo "${machine:-$(uname -m)}" | sed 's/aarch64/arm64/; s/amd64/x86_64/')"
host="$os"
[[ "$target" == *-apple-darwin ]] && os=macos
name="fluxa-$version-$os-$arch"
portable="$name-portable"

rm -rf "$dist"
mkdir -p "$stage"

if [[ "$os" == macos && "$host" == linux ]]; then
    cross="$(compgen -c "${machine}-apple-darwin" | grep -m1 -E 'clang$')" || { echo "osxcross is not on PATH" >&2; exit 1; }
    cross="${cross%-clang}"
    triple="${target//-/_}"
    upper="${triple^^}"
    export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"
    export "CC_$triple=$cross-clang" "CXX_$triple=$cross-clang++" "AR_$triple=$cross-ar"
    export "CARGO_TARGET_${upper}_LINKER=$cross-clang"
fi

cargo build --release --manifest-path "$native/Cargo.toml" -p fluxa-desktop ${target:+--target "$target"}
target_dir="$(cargo metadata --manifest-path "$native/Cargo.toml" --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
bin="$target_dir/${target:+$target/}release/fluxa-desktop"
[[ "$os" == windows ]] && bin="$bin.exe"

bundled_libs() {
    find "$mpv_lib" -maxdepth 1 \( -type f -o -type l \) \
        ! -name '*backup*' ! -name '*.new' ! -name '*.orig' ! -name 'pre-*' "$@"
}

package_linux() {
    local app="$stage/fluxa"
    mkdir -p "$app/lib"
    install -m 755 "$bin" "$app/fluxa-desktop"
    strip --strip-unneeded "$app/fluxa-desktop"
    bundled_libs -exec cp -a {} "$app/lib/" \;
    tar -C "$stage" -czf "$dist/$portable.tar.gz" fluxa
    if [[ "$arch" == x86_64 ]]; then
        "$root/scripts/package-linux-installers.sh" "$app" "$version" "$dist"
    fi
}

package_windows() {
    local app="$stage/Fluxa"
    mkdir -p "$app"
    cp "$bin" "$app/fluxa-desktop.exe"
    cp "$mpv_lib"/*.dll "$app/"
    (cd "$stage" && 7z a -tzip "$dist/$portable.zip" Fluxa >/dev/null)
    local win_app win_dist
    win_app="$(cygpath -w "$app")"
    win_dist="$(cygpath -w "$dist")"
    ISCC="$(command -v iscc || echo "/c/Program Files (x86)/Inno Setup 6/ISCC.exe")"
    MSYS2_ARG_CONV_EXCL="*" "$ISCC" "/DAppVersion=$version" "/DSourceDir=$win_app" "/DOutputDir=$win_dist" "$(cygpath -w "$root/packaging/windows/fluxa.iss")"
}

package_macos() {
    local app="$stage/Fluxa.app"
    local contents="$app/Contents"
    mkdir -p "$contents/MacOS" "$contents/Resources/lib"
    install -m 755 "$bin" "$contents/MacOS/fluxa-desktop"
    if [[ "$host" == linux ]]; then
        llvm-strip -x "$contents/MacOS/fluxa-desktop"
    else
        strip -x "$contents/MacOS/fluxa-desktop"
    fi
    cp -a "$mpv_lib"/*.dylib "$contents/Resources/lib/"
    make_icns "$contents/Resources/Fluxa.icns"
    cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Fluxa</string>
    <key>CFBundleDisplayName</key><string>Fluxa</string>
    <key>CFBundleIdentifier</key><string>com.fluxa.desktop</string>
    <key>CFBundleExecutable</key><string>fluxa-desktop</string>
    <key>CFBundleIconFile</key><string>Fluxa</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>12.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>LSApplicationCategoryType</key><string>public.app-category.entertainment</string>
</dict>
</plist>
PLIST
    if [[ "$host" == linux ]]; then
        rcodesign sign "$app"
        (cd "$stage" && zip -qry "$dist/$portable.zip" Fluxa.app)
        ln -s /Applications "$stage/Applications"
        xorriso -as mkisofs -quiet -r -hfsplus -V Fluxa -o "$dist/$name.dmg" "$stage"
    else
        codesign --force --deep --sign - "$app"
        ditto -c -k --keepParent "$app" "$dist/$portable.zip"
        ln -s /Applications "$stage/Applications"
        hdiutil create -volname Fluxa -srcfolder "$stage" -ov -format UDZO "$dist/$name.dmg" >/dev/null
    fi
}

make_icns() {
    local out="$1" set="$stage/Fluxa.iconset" size
    mkdir -p "$set"
    for size in 16 32 64 128 256 512 1024; do
        rsvg-convert -w "$size" -h "$size" "$root/shared/brand/fluxa-tile.svg" -o "$set/raw_$size.png"
    done
    for size in 16 32 128 256 512; do
        cp "$set/raw_$size.png" "$set/icon_${size}x${size}.png"
        cp "$set/raw_$((size * 2)).png" "$set/icon_${size}x${size}@2x.png"
    done
    rm -f "$set"/raw_*.png
    if [[ "$host" == linux ]]; then
        python3 - "$set" "$out" <<'PY'
import struct, sys
from pathlib import Path

icons = Path(sys.argv[1])
body = b""
for kind, size in (("icp4", "16x16"), ("icp5", "32x32"), ("ic07", "128x128"), ("ic08", "256x256"), ("ic09", "512x512"),
                   ("ic11", "16x16@2x"), ("ic12", "32x32@2x"), ("ic13", "128x128@2x"), ("ic14", "256x256@2x"), ("ic10", "512x512@2x")):
    png = (icons / f"icon_{size}.png").read_bytes()
    body += kind.encode() + struct.pack(">I", len(png) + 8) + png
Path(sys.argv[2]).write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + body)
PY
    else
        iconutil -c icns "$set" -o "$out"
    fi
    rm -rf "$set"
}

write_update_keys() {
    local keys="$dist/$name.updatekeys"
    case "$os" in
        linux)
            echo "linux-$arch=$portable.tar.gz" > "$keys"
            if [[ "$arch" == x86_64 ]]; then
                printf '%s\n' \
                    "linux-x86_64-appimage=$name.AppImage" \
                    "linux-x86_64-deb=fluxa-$version-linux-amd64.deb" \
                    "linux-x86_64-rpm=$name.rpm" >> "$keys"
            fi
            ;;
        windows) printf '%s\n' "windows-$arch=$portable.zip" "windows-$arch-setup=$name-setup.exe" > "$keys" ;;
        macos) echo "macos-$arch=$portable.zip" > "$keys" ;;
    esac
    while IFS== read -r _ file; do
        [[ -f "$dist/$file" ]] || { echo "update asset $file was not built" >&2; exit 1; }
    done < "$keys"
}

"package_$os"
write_update_keys
rm -rf "$stage"
(cd "$dist" && ls -1)
