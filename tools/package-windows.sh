#!/bin/bash
# tools/package-windows.sh [graviton.exe]: packs a cross-built Windows binary and a signed update list
# into target/publish for src/shell/update.rs on Windows (for = windows-x86_64).
# Never uploads anything and never touches the release on GitHub. The release key is GRAVITON_KEY, or
# ~/.config/graviton-release/key.pem, and its public half must be src/shell/release.pub.
# Defaults to target/win-gnu/x86_64-pc-windows-gnu/fast/graviton.exe. Optional env: STRIP (strip tool).
set -euo pipefail
cd "$(dirname "$0")/.."
KEY=${GRAVITON_KEY:-$HOME/.config/graviton-release/key.pem}
BIN=${1:-target/win-gnu/x86_64-pc-windows-gnu/fast/graviton.exe}
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
FOR=windows-x86_64
no() { echo "$*" >&2; exit 1; }

[ -f "$BIN" ] || no "No Windows binary at $BIN. Cross-build it first or pass the path."
[ "$(head -c 2 "$BIN")" = "MZ" ] || no "$BIN is not a PE executable (missing MZ header)."
[ -z "$(find src ui filters third_party Cargo.toml Cargo.lock -newer "$BIN" -type f | head -1)" ] || no "The source has changed since $BIN was built."
[ -f "$KEY" ] || no "No release key at $KEY (set GRAVITON_KEY)."
[ "$(openssl pkey -in "$KEY" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n')" = "$(cat src/shell/release.pub)" ] || no "$KEY does not belong to src/shell/release.pub."

# Strip only the copy in the staging folder, leaving the original binary untouched.
STRIP=${STRIP:-$(command -v x86_64-w64-mingw32-strip 2>/dev/null || true)}
if [ -z "$STRIP" ]; then
  for d in ${MINGW_BIN:+$MINGW_BIN} /home/vm/.local/share/graviton-dev/work/mingw/llvm-mingw-*/bin; do
    if [ -x "$d/x86_64-w64-mingw32-strip" ]; then STRIP=$d/x86_64-w64-mingw32-strip; break; fi
  done
fi

O=$PWD/target/publish; D=$O/graviton-$V; F=graviton-$V-$FOR.tar.gz; L=update-$FOR.txt
rm -rf "$D"; mkdir -p "$D"
cp "$BIN" "$D/graviton.exe"
[ -z "$STRIP" ] || "$STRIP" "$D/graviton.exe"
cp LICENSE NOTICE README.md THIRD-PARTY-LICENSES.txt "$D"
chmod 755 "$D/graviton.exe"
chmod 644 "$D/LICENSE" "$D/NOTICE" "$D/README.md" "$D/THIRD-PARTY-LICENSES.txt"
tar --sort=name --format=gnu --owner=0 --group=0 --mtime='UTC 1970-01-01' -cf - -C "$O" "graviton-$V" | gzip -n -9 > "$O/$F"
printf 'graviton %s\nfor %s\nfile %s\nsize %s\nsha256 %s\n' "$V" "$FOR" "$F" "$(stat -c %s "$O/$F")" "$(sha256sum "$O/$F" | cut -d' ' -f1)" > "$O/$L"
openssl pkeyutl -sign -rawin -inkey "$KEY" -in "$O/$L" -out "$O/sign"
printf 'signature %s\n' "$(od -An -v -tx1 "$O/sign" | tr -d ' \n')" >> "$O/$L"
rm -f "$O/sign"
cat "$O/$L"
