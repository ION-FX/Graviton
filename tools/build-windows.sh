#!/bin/bash
# tools/build-windows.sh: builds Graviton for Windows for the download page: target/windows/graviton.exe, and its icon for
# the installer. Then tools/package-windows.sh packs it.
#
# Runs in Git Bash on Windows, and on Linux. Needs llvm-mingw (https://github.com/mstorsjo/llvm-mingw/releases, the one with
# ucrt) with its bin folder in PATH, and Rust's libraries: rustup target add x86_64-pc-windows-gnullvm
#
# On Windows it builds twice, as tools/release.sh does: first one that counts what runs, then the real one, optimised with
# what was counted. That one's scripts run up to a quarter faster. Takes about ten minutes. `PLAIN=1` leaves it out.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=target/windows; TARGET=x86_64-pc-windows-gnullvm
command -v x86_64-w64-mingw32-clang > /dev/null || { echo "llvm-mingw is missing: its bin folder belongs in PATH." >&2; exit 1; }
mkdir -p "$OUT"

# Those who build it themselves get new versions from the source, so only this one looks for releases.
export GRAVITON_UPDATES=${GRAVITON_UPDATES-https://github.com/ION-FX/Graviton/releases}
# Relative to the folder of Cargo.toml, as Windows and Git Bash write paths differently.
export GRAVITON_ICON=$OUT/graviton.ico
# Without the second and third, the program would have the folders of this computer in it, and with them the user's name.
path() { if command -v cygpath > /dev/null; then cygpath -m "$1"; else echo "$1"; fi; }
flags=(-Ctarget-feature=+crt-static "--remap-path-prefix=$(path "${CARGO_HOME:-$HOME/.cargo}")=cargo" "--remap-path-prefix=$(path "$PWD")=graviton")
unset RUSTFLAGS
build() { # FLAGS_FOR_RUST…
  (export CARGO_ENCODED_RUSTFLAGS=$(IFS=$'\x1f'; echo "${flags[*]}${1:+$'\x1f'}$*"); cargo build --release --target "$TARGET" --target-dir "$OUT/build")
}
if [ -n "${PLAIN:-}" ] || ! command -v cygpath > /dev/null; then
  build
else
  # The compilers for C and Rust are both LLVM, so the counts of both are in one file. From nothing, as cargo does not see
  # that counts in the same place have changed.
  rm -rf "$OUT"/{build,tape,count,home,home-programs}; mkdir -p "$OUT"/{tape,count}; COUNT=$(path "$PWD/$OUT/count")
  . tools/train.sh; tape
  GRAVITON_JS_COUNT=$COUNT build "-Cprofile-generate=$COUNT"
  train "$OUT/build/$TARGET/release/graviton.exe"
  llvm-profdata merge -o "$OUT/count/all.profdata" "$OUT/count"/*.profraw
  # What the training did not show is optimised as usual and not for size.
  GRAVITON_JS_COUNTED=$COUNT/all.profdata build "-Cprofile-use=$COUNT/all.profdata" -Cllvm-args=-pgso=false
fi
cp "$OUT/build/$TARGET/release/graviton.exe" "$OUT/graviton.exe"
if grep -aqiF -e "$(path "$HOME")/" -e "$(cygpath -w "$HOME" 2> /dev/null || echo "$HOME/.")" "$OUT/graviton.exe"; then
  echo "$OUT/graviton.exe has paths of this computer in it." >&2; exit 1
fi
ls -l "$OUT/graviton.exe"
