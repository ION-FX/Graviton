#!/bin/bash
# tools/release.sh: builds the fastest Graviton, for the download page: target/pgo/graviton. Takes about ten minutes.
#
# `cargo build --release` is all that a good browser needs. This does more: it builds one that counts how often every piece
# of code runs, lets that work through the site in tests/train, and builds again with what was counted.
#
# Needs gcc and Rust's own llvm-profdata: rustup component add llvm-tools
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=$PWD/target/pgo; HOST=$(rustc -vV | sed -n 's/^host: //p')
PROFDATA=${LLVM_PROFDATA:-$(rustc --print sysroot)/lib/rustlib/$HOST/bin/llvm-profdata}
[ -x "$PROFDATA" ] || { echo "llvm-profdata is missing. Get it with: rustup component add llvm-tools" >&2; exit 1; }
# From nothing, as cargo does not see that counts in the same place have changed.
[ ! -e "$OUT" ] || { echo "$OUT is left from the last time. Delete that folder first." >&2; exit 1; }
mkdir -p "$OUT"/{tape,count}

. tools/train.sh; tape

# Those who build it themselves get new versions from the source, so only this one looks for releases.
export GRAVITON_UPDATES=${GRAVITON_UPDATES-https://github.com/ION-FX/Graviton/releases}

build() { # FLAGS_FOR_RUST…
  (IFS=$'\x1f'; CARGO_ENCODED_RUSTFLAGS="$*" CARGO_TARGET_DIR="$OUT/build" cargo build --release --target "$HOST")
}
GRAVITON_JS_COUNT=$OUT/count build "-Cprofile-generate=$OUT/count" -Clink-arg=-fprofile-generate

train "$OUT/build/$HOST/release/graviton"
"$PROFDATA" merge -o "$OUT/count/rust.profdata" "$OUT/count"/*.profraw
"$PROFDATA" show --covered "$OUT/count/rust.profdata" | sed 's/.*;//' > "$OUT/count/ran.txt"

# What the training did not show is optimised as usual and not for size: video, for example, needs libraries that may be
# missing here. Rust's own linker, lld, also puts in one place what runs often, and in another what ran at all, which saves
# 0.2 MB of memory. Other linkers cannot.
LINK=-Wl,-z,keep-text-section-prefix,--no-warn-symbol-ordering,--symbol-ordering-file=$OUT/count/ran.txt
echo 'fn main() {}' | rustc -o "$OUT/try" "-Clink-arg=$LINK" - 2> /dev/null || LINK=-Wl,-O1
GRAVITON_JS_COUNTED=$OUT/count build "-Cprofile-use=$OUT/count/rust.profdata" -Cllvm-args=-pgso=false "-Clink-arg=$LINK"
cp "$OUT/build/$HOST/release/graviton" "$OUT/graviton"; ls -l "$OUT/graviton"
