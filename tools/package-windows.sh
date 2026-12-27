#!/bin/bash
# tools/package-windows.sh [graviton.exe]: packs a Windows binary (default: what tools/build-windows.sh has built) into
# target/publish:
#   graviton-V-windows-x86_64-setup.exe      the installer, if Inno Setup 6 is there (Windows only, or set ISCC)
#   graviton-V-windows-x86_64-portable.zip   to unpack anywhere; keeps settings and tabs in its own folder
#   graviton-V-windows-x86_64.tar.gz         what src/shell/update.rs fetches
#   update-windows-x86_64.txt                the signed list for that, if the key for releases is there
# They have the decoders with them that tools/build-media.sh has built, or that are in MEDIA. Their source has to be where
# they are: tools/package-linux.sh puts it there. Never uploads anything and never touches the release on GitHub. The release key is GRAVITON_KEY, or
# ~/.config/graviton-release/key.pem, and its public half must be src/shell/release.pub. Optional env: STRIP (strip tool).
set -euo pipefail
cd "$(dirname "$0")/.."
KEY=${GRAVITON_KEY:-$HOME/.config/graviton-release/key.pem}
BIN=${1:-target/windows/graviton.exe}; ICON=target/windows/graviton.ico
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
FOR=windows-x86_64; MEDIA=${MEDIA:-target/media/graviton-media.dll}
no() { echo "$*" >&2; exit 1; }

[ -f "$BIN" ] || no "No Windows binary at $BIN. Run tools/build-windows.sh first or pass the path."
[ -f "$MEDIA" ] || no "The decoders for videos are not at $MEDIA. They come from tools/build-media.sh, which runs on Linux."
[ "$(head -c 2 "$BIN")" = "MZ" ] || no "$BIN is not a PE executable (missing MZ header)."
[ -z "$(find src ui filters third_party build.rs Cargo.toml Cargo.lock -newer "$BIN" -type f | head -1)" ] || no "The source has changed since $BIN was built."
if [ -f "$KEY" ]; then
  [ "$(openssl pkey -in "$KEY" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n')" = "$(cat src/shell/release.pub)" ] || no "$KEY does not belong to src/shell/release.pub."
elif [ -n "${GRAVITON_KEY:-}" ]; then
  no "No release key at $KEY."
fi

# Strip only the copy in the staging folder, leaving the original binary untouched.
STRIP=${STRIP:-$(command -v x86_64-w64-mingw32-strip 2>/dev/null || true)}
if [ -z "$STRIP" ]; then
  for d in ${MINGW_BIN:+$MINGW_BIN} /home/vm/.local/share/graviton-dev/work/mingw/llvm-mingw-*/bin; do
    if [ -x "$d/x86_64-w64-mingw32-strip" ]; then STRIP=$d/x86_64-w64-mingw32-strip; break; fi
  done
fi

# Everything is made in a new folder and then takes the place of what was there, file by file.
O=$PWD/target/publish; mkdir -p "$O"; W=$(mktemp -d "$O/new-XXXXXX"); trap 'rm -rf -- "${W:?}"' EXIT
D=$W/graviton-$V; F=graviton-$V-$FOR.tar.gz; L=update-$FOR.txt; Z=graviton-$V-$FOR-portable.zip
mkdir -p "$D" "$W/out" "$W/portable/Graviton/Graviton-Data"
cp "$BIN" "$D/graviton.exe"
[ -z "$STRIP" ] || "$STRIP" "$D/graviton.exe"
cp "$MEDIA" "$D/graviton-media.dll"; cp LICENSE NOTICE README.md THIRD-PARTY-LICENSES.txt "$D"
chmod 755 "$D/graviton.exe"
chmod 644 "$D/graviton-media.dll" "$D/LICENSE" "$D/NOTICE" "$D/README.md" "$D/THIRD-PARTY-LICENSES.txt"
tar --sort=name --format=gnu --owner=0 --group=0 --mtime='UTC 1970-01-01' -cf - -C "$W" "graviton-$V" | gzip -n -9 > "$W/out/$F"

# The same files, and the folder that makes Graviton keep everything next to itself.
cp "$D"/* "$W/portable/Graviton"; cp "tools/windows/About this folder.txt" "$W/portable/Graviton/Graviton-Data"
if command -v zip > /dev/null; then
  (cd "$W/portable" && zip -q -9 -r "$W/out/$Z" Graviton)
else
  # Windows has a tar that writes zip files, too. The one of Git Bash cannot.
  (cd "$W/portable" && "$(cygpath -u "$SYSTEMROOT")/System32/tar.exe" --format zip -cf "../out/$Z" Graviton)
fi

if [ -z "${ISCC:-}" ]; then
  for i in "${LOCALAPPDATA:-}/Programs/Inno Setup 6/ISCC.exe" "/c/Program Files (x86)/Inno Setup 6/ISCC.exe" "/c/Program Files/Inno Setup 6/ISCC.exe"; do
    if [ -f "$i" ]; then ISCC=$i; break; fi
  done
fi
if [ -n "${ISCC:-}" ]; then
  o=("/DVersion=$V" "/DFrom=$(cygpath -w "$D")" "/DTo=$(cygpath -w "$W/out")")
  [ ! -f "$ICON" ] || o+=("/DIcon=$(cygpath -w "$PWD/$ICON")")
  # For trying it out: another folder in the place of the user's settings and tabs.
  [ -z "${DATA:-}" ] || o+=("/DData=$DATA")
  # Git Bash would take the options for paths.
  MSYS2_ARG_CONV_EXCL='*' "$ISCC" /Q "${o[@]}" 'tools\windows\setup.iss'
else
  echo "No installer: Inno Setup 6 is not here (https://jrsoftware.org/isinfo.php, or set ISCC)." >&2
fi

if [ -f "$KEY" ]; then
  L=$W/out/$L; F=$W/out/$F
  printf 'graviton %s\nfor %s\nfile %s\nsize %s\nsha256 %s\n' "$V" "$FOR" "${F##*/}" "$(stat -c %s "$F")" "$(sha256sum "$F" | cut -d' ' -f1)" > "$L"
  openssl pkeyutl -sign -rawin -inkey "$KEY" -in "$L" -out "$W/sign"
  printf 'signature %s\n' "$(od -An -v -tx1 "$W/sign" | tr -d ' \n')" >> "$L"
  cat "$L"
else
  echo "No update list: the key for releases is not here. Without it no Graviton updates itself to this version." >&2
fi
(cd "$W/out"; mv -f -- * "$O"; cd "$O"; ls -l -- *"$V-$FOR"* "update-$FOR.txt" 2> /dev/null || true)
