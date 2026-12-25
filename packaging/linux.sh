#!/bin/bash
# Makes the packages for Linux from target/release/rustytex and dist-tex/TinyTeX:
# a .deb for Ubuntu, Debian and their relatives, and an archive that works everywhere, from which
# PKGBUILD makes the package for Arch. Usage: bash packaging/linux.sh
set -euo pipefail
field() { sed -n "s/^$1 = \"\(.*\)\"$/\1/p" Cargo.toml | head -1; }
version=$(field version)
repository=$(field repository)
mkdir -p dist
work=$(mktemp -d)

# The archive.
app=$work/rustyteX
install -Dm755 target/release/rustytex "$app/rustytex"
install -d "$app/resources"
cp -a dist-tex/TinyTeX "$app/resources/"
install -Dm644 packaging/rustytex.desktop "$app/share/applications/rustytex.desktop"
install -Dm644 packaging/rustytex.svg "$app/share/icons/hicolor/scalable/apps/rustytex.svg"
install -Dm644 packaging/rustytex.png "$app/share/icons/hicolor/256x256/apps/rustytex.png"
install -m644 LICENSE "$app/LICENSE.txt"
install -m644 THIRD-PARTY-LICENSES.html "$app/"
chmod -R u+w,go-w,a+rX "$app"
tar -C "$work" --owner=0 --group=0 -c rustyteX | xz -T0 -9 > "dist/rustyteX-$version-linux-x64-portable.tar.xz"

# The same files at the places where Ubuntu wants them.
deb=$work/deb
install -d "$deb/DEBIAN" "$deb/usr/lib/rustytex" "$deb/usr/bin" "$deb/usr/share/doc/rustytex"
mv "$app/rustytex" "$app/resources" "$deb/usr/lib/rustytex/"
mv "$app/share/applications" "$app/share/icons" "$deb/usr/share/"
mv "$app/LICENSE.txt" "$deb/usr/share/doc/rustytex/copyright"
mv "$app/THIRD-PARTY-LICENSES.html" "$deb/usr/share/doc/rustytex/"
ln -s ../lib/rustytex/rustytex "$deb/usr/bin/rustytex"
# The window toolkit loads most of its libraries only when the app runs. TeX needs the others.
cat > "$deb/DEBIAN/control" <<CONTROL
Package: rustytex
Version: $version
Architecture: amd64
Maintainer: rustyteX <$repository/issues>
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Section: editors
Priority: optional
Homepage: $repository
Depends: ca-certificates, curl, libc6 (>= 2.35), libcrypt1, libegl1, libfontconfig1, libgcc-s1, libgl1, libwayland-client0, libwayland-cursor0, libwayland-egl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon-x11-0, libxkbcommon0, perl, xz-utils
Recommends: ghostscript, git, xdg-desktop-portal
Description: Offline LaTeX reader, editor and compiler
 Write LaTeX documents and see their PDF at once. TeX is included, so nothing
 else has to be installed. Other LaTeX packages are added when a document
 needs them.
CONTROL
dpkg-deb --root-owner-group -Zxz -z9 --build "$deb" "dist/rustytex_${version}_amd64.deb"
ls -l dist
