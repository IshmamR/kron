#!/usr/bin/env bash
# Builds Kron as an AppImage, target/appimage/Kron-<version>-x86_64.AppImage,
# from a release build, with the licences. Needs `appimagetool` on PATH or
# APPIMAGETOOL set to it, `rsvg-convert`, `desktop-file-validate` (which
# appimagetool runs), and `cargo about` for the
# third-party licences. Build on the oldest distribution to support: the
# AppImage runs on ones with the same glibc or newer.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
id=io.github.ishmamr.Kron
packaging=packaging/linux
out=target/appimage
appdir=$out/Kron.AppDir

cargo build --release --locked
mkdir -p "$out"
cargo about generate --fail --output-file "$out/THIRD-PARTY-LICENSES.html" about.hbs

rm -rf "$appdir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/lib" "$appdir/usr/share/applications" \
    "$appdir/usr/share/icons/hicolor/scalable/apps" "$appdir/usr/share/icons/hicolor/256x256/apps" \
    "$appdir/usr/share/doc/kron"
cp target/release/kron "$appdir/usr/bin/"
cp "$packaging/$id.desktop" "$appdir/usr/share/applications/"
cp "$packaging/$id.desktop" "$appdir/"
cp "$packaging/$id.svg" "$appdir/usr/share/icons/hicolor/scalable/apps/"
rsvg-convert -w 256 -h 256 "$packaging/$id.svg" -o "$appdir/usr/share/icons/hicolor/256x256/apps/$id.png"
cp "$appdir/usr/share/icons/hicolor/256x256/apps/$id.png" "$appdir/$id.png"
ln -sf "$id.png" "$appdir/.DirIcon"
cp LICENSE PRIVACY.md "$out/THIRD-PARTY-LICENSES.html" "$appdir/usr/share/doc/kron/"
# Notices for what crates embed, which cargo about doesn't list: Typst's
# fonts and the Lucide icons.
crate_directory() {
    cargo metadata --format-version 1 --locked | python3 -c '
import json, os, sys
name = sys.argv[1]
for package in json.load(sys.stdin)["packages"]:
    if package["name"] == name:
        print(os.path.dirname(package["manifest_path"]))
        break
' "$1"
}
cp "$(crate_directory typst-assets)/NOTICE" "$appdir/usr/share/doc/kron/FONT-LICENSES.txt"
cp "$(crate_directory gpui-kit-assets)/LICENSE-LUCIDE" "$appdir/usr/share/doc/kron/LUCIDE-LICENSE.txt"

# Not every desktop has the keyboard libraries for X11 installed; the rest
# (X11, Wayland, Vulkan, glibc) must come from the system's own.
for library in libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1; do
    # Reads to the end: stopping early would fail ldconfig on a closed pipe.
    path=$(ldconfig -p | awk -v name="$library" '$1 == name && /x86-64/ && !found { print $NF; found = 1 }')
    if [ -z "$path" ]; then
        echo "appimage: $library isn't installed to bundle" >&2
        exit 1
    fi
    cp -L "$path" "$appdir/usr/lib/"
done

cat > "$appdir/AppRun" <<'APPRUN'
#!/bin/sh
here=$(dirname "$(readlink -f "$0")")
export LD_LIBRARY_PATH="$here/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
exec "$here/usr/bin/kron" "$@"
APPRUN
chmod +x "$appdir/AppRun"

ARCH=x86_64 "${APPIMAGETOOL:-appimagetool}" --no-appstream "$appdir" "$out/Kron-$version-x86_64.AppImage"
echo "$out/Kron-$version-x86_64.AppImage"
