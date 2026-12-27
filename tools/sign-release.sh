#!/bin/bash
# tools/sign-release.sh: lets every Graviton update itself to the release of the version in Cargo.toml. The workflow
# (.github/workflows/build.yml) has built that and put it on GitHub when the tag was pushed, but it does not have the key for
# releases, and must not: see tools/publish.sh. This signs what is there, on the computer that has the key, and makes the
# release the latest one. DRY=1 only makes the lists, in target/sign.
#
# What gets signed runs on the computers of everybody who has Graviton. Make sure that the tag is what you want them to have,
# and that the workflow has built it from that. Needs `gh`, signed in, and the key: GRAVITON_KEY, or
# ~/.config/graviton-release/key.pem.
set -euo pipefail
cd "$(dirname "$0")/.."
REPO=${GRAVITON_REPO:-ION-FX/Graviton}; KEY=${GRAVITON_KEY:-$HOME/.config/graviton-release/key.pem}
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); O=$PWD/target/sign
no() { echo "$*" >&2; exit 1; }
[ -f "$KEY" ] || no "No release key at $KEY."
[ "$(openssl pkey -in "$KEY" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n')" = "$(cat src/shell/release.pub)" ] || no "$KEY does not belong to src/shell/release.pub."

mkdir -p "$O"; cd "$O"
gh release download "v$V" --repo "$REPO" --clobber --pattern '*.tar.gz' --pattern SHA256SUMS
sha256sum -c --ignore-missing --strict SHA256SUMS
lists=()
for FOR in linux-x86_64 windows-x86_64; do
  F=graviton-$V-$FOR.tar.gz; L=update-$FOR.txt
  printf 'graviton %s\nfor %s\nfile %s\nsize %s\nsha256 %s\n' "$V" "$FOR" "$F" "$(stat -c %s "$F")" "$(sha256sum "$F" | cut -d' ' -f1)" > "$L"
  openssl pkeyutl -sign -rawin -inkey "$KEY" -in "$L" -out sign
  printf 'signature %s\n' "$(od -An -v -tx1 sign | tr -d ' \n')" >> "$L"; cat "$L"; lists+=("$L")
done
[ -z "${DRY:-}" ] || exit 0
gh release upload "v$V" --repo "$REPO" --clobber "${lists[@]}"
gh release edit "v$V" --repo "$REPO" --latest
