#!/bin/bash
# tools/sign-release.sh: lets every Graviton update itself to the release of the version in Cargo.toml. The workflow
# (.github/workflows/build.yml) has built that and put it on GitHub when the tag was pushed, but it does not have the key for
# releases, and must not: see tools/publish.sh. This signs what is there, on the computer that has the key, and makes the
# release the latest one. DRY=1 only makes the lists, in target/sign.
#
# What gets signed runs on the computers of everybody who has Graviton. Make sure that the tag is what you want them to have,
# and check it out: this only signs for the commit that it is run from. That the files of the release are the ones that the
# workflow has built from that commit is not taken from the release, where whoever gets into the account can put anything.
# GitHub attests it for each file (the job `release` of the workflow asks for that), and without that nothing is signed.
#
# GRAVITON_VALID_DAYS=30 makes lists that hold for that many days only. After that no Graviton that knows of this takes them
# any more, so that an old list cannot be put in the place of a newer one for long. But then this has to be run again in
# time, for as long as the release is the latest one, or nobody gets an update. Without it a list holds for ever.
#
# Needs a `gh` that has `gh attestation verify` with `--source-digest`, signed in, and the key: GRAVITON_KEY, or
# ~/.config/graviton-release/key.pem.
set -euo pipefail
cd "$(dirname "$0")/.."
REPO=${GRAVITON_REPO:-ION-FX/Graviton}; KEY=${GRAVITON_KEY:-$HOME/.config/graviton-release/key.pem}
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); O=$PWD/target/sign
no() { echo "$*" >&2; exit 1; }
[ -f "$KEY" ] || no "No release key at $KEY."
[ "$(openssl pkey -in "$KEY" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n')" = "$(cat src/shell/release.pub)" ] || no "$KEY does not belong to src/shell/release.pub."
# The commit of the tag as it is here, which is the one that was looked at. The files must have been built from it.
C=$(git rev-parse --verify --quiet "refs/tags/v$V^{commit}") || no "There is no tag v$V here. Get it with: git fetch --tags"
[ "$(git rev-parse HEAD)" = "$C" ] || no "This is not the commit of the tag v$V. Check that out first."

mkdir -p "$O"; cd "$O"
# Nothing from an earlier time is to be taken for a file of this release.
rm -f ./*.tar.gz SHA256SUMS
gh release download "v$V" --repo "$REPO" --clobber --pattern '*.tar.gz' --pattern SHA256SUMS
for FOR in linux-x86_64 windows-x86_64; do
  F=graviton-$V-$FOR.tar.gz
  [ -f "$F" ] || no "The release has no $F."
  [ "$(awk -v f="$F" '$2 == f { print $1 }' SHA256SUMS)" = "$(sha256sum "$F" | cut -d' ' -f1)" ] || no "$F is not what SHA256SUMS of the release says."
  gh attestation verify "$F" --repo "$REPO" --signer-workflow "$REPO/.github/workflows/build.yml" --source-ref "refs/tags/v$V" --source-digest "$C" --deny-self-hosted-runners \
    || no "GitHub does not attest that the workflow has built $F from the commit of v$V, or this gh cannot ask for that. Nothing is signed."
done
lists=()
for FOR in linux-x86_64 windows-x86_64; do
  F=graviton-$V-$FOR.tar.gz; L=update-$FOR.txt
  printf 'graviton %s\nfor %s\nfile %s\nsize %s\nsha256 %s\n' "$V" "$FOR" "$F" "$(stat -c %s "$F")" "$(sha256sum "$F" | cut -d' ' -f1)" > "$L"
  [ -z "${GRAVITON_VALID_DAYS:-}" ] || printf 'until %s\n' "$(($(date +%s) + GRAVITON_VALID_DAYS * 86400))" >> "$L"
  openssl pkeyutl -sign -rawin -inkey "$KEY" -in "$L" -out sign
  printf 'signature %s\n' "$(od -An -v -tx1 sign | tr -d ' \n')" >> "$L"; cat "$L"; lists+=("$L")
done
[ -z "${DRY:-}" ] || exit 0
gh release upload "v$V" --repo "$REPO" --clobber "${lists[@]}"
gh release edit "v$V" --repo "$REPO" --latest
