#!/bin/bash
# tools/publish.sh NOTES.md: puts what tools/release.sh and tools/build-media.sh have built on GitHub, as the release of the version in Cargo.toml.
# From then on every Graviton that updates by itself gets it. DRY=1 only makes the files, in target/publish.
#
# Needs a token for the repository in GH_TOKEN (or `gh`, signed in), and the key for releases, which belongs neither
# into the repository nor on GitHub: GRAVITON_KEY, or ~/.config/graviton-release/key.pem. Its public half is
# src/shell/release.pub. Without the key nobody can release anything that a Graviton out there would take, so keep
# a copy in a safe place. A new one: openssl genpkey -algorithm ed25519 -out key.pem
set -euo pipefail
cd "$(dirname "$0")/.."
REPO=${GRAVITON_REPO:-ION-FX/Graviton}; KEY=${GRAVITON_KEY:-$HOME/.config/graviton-release/key.pem}; BIN=target/pgo/graviton
NOTES=$(realpath "${1:?the file with what is new}"); V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); FOR=linux-$(uname -m)
no() { echo "$*" >&2; exit 1; }

[ "$("$BIN" --version)" = "Graviton $V" ] || no "$BIN is not version $V. Run tools/release.sh first."
[ -z "$(find src ui filters third_party Cargo.toml Cargo.lock -newer "$BIN" -type f | head -1)" ] || no "The source has changed since $BIN was built."
[ -f target/media/graviton-media.so ] && [ -f target/media/source.tar.xz ] || no "The decoders for videos are missing. Run tools/build-media.sh first."
grep -q "$REPO/releases" "$BIN" || no "$BIN does not look for updates."
[ "$(openssl pkey -in "$KEY" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n')" = "$(cat src/shell/release.pub)" ] || no "$KEY does not belong to src/shell/release.pub."

O=$PWD/target/publish; D=$O/graviton-$V; F=graviton-$V-$FOR.tar.gz; L=update-$FOR.txt; M=graviton-$V-media-source.tar.xz; mkdir -p "$D"
cp target/media/source.tar.xz "$O/$M"
cp "$BIN" target/media/graviton-media.so LICENSE NOTICE README.md THIRD-PARTY-LICENSES.txt "$D"; strip "$D/graviton"
tar --owner=0 --group=0 -C "$O" -czf "$O/$F" "graviton-$V"
printf 'graviton %s\nfor %s\nfile %s\nsize %s\nsha256 %s\n' "$V" "$FOR" "$F" "$(stat -c %s "$O/$F")" "$(sha256sum "$O/$F" | cut -d' ' -f1)" > "$O/$L"
# As in tools/sign-release.sh: a list that only holds for so many days.
[ -z "${GRAVITON_VALID_DAYS:-}" ] || printf 'until %s\n' "$(($(date +%s) + GRAVITON_VALID_DAYS * 86400))" >> "$O/$L"
openssl pkeyutl -sign -rawin -inkey "$KEY" -in "$O/$L" -out "$O/sign"
printf 'signature %s\n' "$(od -An -v -tx1 "$O/sign" | tr -d ' \n')" >> "$O/$L"; cat "$O/$L"
[ -z "${DRY:-}" ] || exit 0

[ -z "$(git status --porcelain)" ] || no "There are changes that are not committed."
C=$(git rev-parse HEAD); TOKEN=${GH_TOKEN:-$(gh auth token)}
api() { curl -sS --fail-with-body -H @<(echo "Authorization: Bearer $TOKEN") -H "Accept: application/vnd.github+json" "$@"; }
get() { python3 -I -c 'import json,sys; print(json.load(sys.stdin)[sys.argv[1]])' "$1"; }
api "https://api.github.com/repos/$REPO/commits/$C" > /dev/null || no "Push the commit first."
# Nobody sees it before everything is there.
ID=$(python3 -I -c 'import json,sys; v,c,n=sys.argv[1:]; print(json.dumps({"tag_name":"v"+v,"target_commitish":c,"name":"Graviton "+v,"body":open(n).read(),"draft":True}))' "$V" "$C" "$NOTES" | api -d @- "https://api.github.com/repos/$REPO/releases" | get id)
for f in "$F" "$L" "$M"; do
  api -H "Content-Type: application/octet-stream" --data-binary @"$O/$f" "https://uploads.github.com/repos/$REPO/releases/$ID/assets?name=$f" | get state
done
api -X PATCH -d '{"draft":false,"make_latest":"true"}' "https://api.github.com/repos/$REPO/releases/$ID" | get html_url
