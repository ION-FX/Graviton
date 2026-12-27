#!/bin/bash
# tools/package-linux.sh [graviton]: packs a Linux binary (default: what tools/release.sh has built) into target/publish:
#   graviton-V-linux-x86_64.tar.gz     to unpack anywhere, and what src/shell/update.rs fetches
#   graviton-V-linux-x86_64.AppImage   one file that runs as it is
#   graviton-V-linux-x86_64.deb        for Debian, Ubuntu, Mint and the like
#   graviton-V-linux-x86_64.rpm        for Fedora, openSUSE and the like
#   graviton-V-media-source.tar.xz     the source of the decoders in all of them, which has to be where they are
# The decoders are those that tools/build-media.sh has built. Never uploads anything. Needs rpmbuild, dpkg-deb, mksquashfs and rsvg-convert:
#   sudo apt install rpm dpkg-dev squashfs-tools librsvg2-bin
# The programs run on systems with a C library at least as new as the one they were built with, so build on an old one.
set -euo pipefail
cd "$(dirname "$0")/.."
BIN=${1:-target/pgo/graviton}; V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); FOR=linux-$(uname -m)
MEDIA=target/media/graviton-media.so; SOURCE=target/media/source.tar.xz
no() { echo "$*" >&2; exit 1; }
[ "$(uname -m)" = x86_64 ] || no "There are only packages for x86_64 yet."
[ "$("$BIN" --version)" = "Graviton $V" ] || no "$BIN is not version $V. Run tools/release.sh first."
[ -z "$(find src ui filters third_party build.rs Cargo.toml Cargo.lock -newer "$BIN" -type f | head -1)" ] || no "The source has changed since $BIN was built."

[ -f "$MEDIA" ] && [ -f "$SOURCE" ] || no "The decoders for videos are missing. Run tools/build-media.sh first."

# What an AppImage begins with: it mounts the rest of the file and starts what is in there.
RUNTIME=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
RUNTIME_SUM=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

O=$PWD/target/publish; mkdir -p "$O"; W=$(mktemp -d "$O/new-XXXXXX"); trap 'rm -rf -- "${W:?}"' EXIT
N=graviton-$V-$FOR; umask 022; mkdir "$W/out"

D=$W/graviton-$V; mkdir "$D"
install -m 755 "$BIN" "$D/graviton"; strip "$D/graviton"
install -m 644 "$MEDIA" "$D"; install -m 644 "$SOURCE" "$W/out/graviton-$V-media-source.tar.xz"
install -m 644 LICENSE NOTICE README.md THIRD-PARTY-LICENSES.txt "$D"
tar --sort=name --format=gnu --owner=0 --group=0 --mtime='UTC 1970-01-01' -cf - -C "$W" "graviton-$V" | gzip -n -9 > "$W/out/$N.tar.gz"

# The files where packages put them.
R=$W/root; S=$R/usr/share
install -D -m 755 "$D/graviton" "$R/usr/bin/graviton"
install -D -m 644 "$MEDIA" "$R/usr/lib/graviton/graviton-media.so"
install -D -m 644 tools/linux/graviton.desktop "$S/applications/graviton.desktop"
install -D -m 644 tools/linux/graviton.svg "$S/icons/hicolor/scalable/apps/graviton.svg"
for n in 16 24 32 48 64 128 256; do
  I=graviton; [ $n -ge 32 ] || I=graviton-small
  mkdir -p "$S/icons/hicolor/${n}x$n/apps"; rsvg-convert -w $n -h $n tools/linux/$I.svg -o "$S/icons/hicolor/${n}x$n/apps/graviton.png"
done
mkdir -p "$S/doc/graviton"; install -m 644 LICENSE NOTICE README.md THIRD-PARTY-LICENSES.txt "$S/doc/graviton"

# The oldest C library that has everything the program and the decoders ask for.
LIBC=$(objdump -T "$D/graviton" "$MEDIA" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)
cp -a "$R" "$W/deb"; mkdir "$W/deb/DEBIAN"; mv "$W/deb/usr/share/doc/graviton/LICENSE" "$W/deb/usr/share/doc/graviton/copyright"
cat > "$W/deb/DEBIAN/control" <<END
Package: graviton
Version: $V
Architecture: amd64
Maintainer: ION-FX <https://github.com/ION-FX/Graviton/issues>
Installed-Size: $(du -sk "$R" | cut -f1)
Depends: libc6 (>= $LIBC), libgcc-s1
Recommends: ffmpeg, libasound2 | libasound2t64, libegl1, libgles2, xdg-utils, fonts-dejavu-core | fonts-liberation | fonts-noto-core
Provides: www-browser
Section: web
Priority: optional
Homepage: https://github.com/ION-FX/Graviton
Description: small web browser with its own engine
 Graviton is a web browser with an engine of its own, made to need little memory.
 It locks itself in with Landlock and a filter for system calls.
END
dpkg-deb --build --root-owner-group -Zxz "$W/deb" "$W/out/$N.deb" > /dev/null

rpmbuild -bb --quiet --target x86_64 --define "_topdir $W/rpm" --define "version $V" --define "from $R" --define "_rpmdir $W/rpms" \
  --define "_build_id_links none" --define "__os_install_post %{nil}" --define "_binary_payload w19.zstdio" tools/linux/graviton.spec
mv "$W"/rpms/x86_64/*.rpm "$W/out/$N.rpm"

A=$W/image; cp -a "$R" "$A"
ln -s usr/bin/graviton "$A/AppRun"; ln -s usr/share/applications/graviton.desktop "$A/graviton.desktop"
cp tools/linux/graviton.svg "$A/graviton.svg"; cp "$S/icons/hicolor/256x256/apps/graviton.png" "$A/.DirIcon"
if [ -n "${APPIMAGE_RUNTIME:-}" ]; then cp "$APPIMAGE_RUNTIME" "$W/runtime"; else curl -sSfL -o "$W/runtime" "$RUNTIME"; fi
echo "$RUNTIME_SUM  $W/runtime" | sha256sum -c --quiet - || no "The runtime for AppImages is not the one that belongs here."
mksquashfs "$A" "$W/files" -all-root -noappend -comp zstd -Xcompression-level 19 -mkfs-time 0 -all-time 0 -quiet -no-progress
cat "$W/runtime" "$W/files" > "$W/out/$N.AppImage"; chmod 755 "$W/out/$N.AppImage"

(cd "$W/out"; mv -f -- * "$O"; cd "$O"; ls -l -- "$N".* "graviton-$V-media-source.tar.xz")
