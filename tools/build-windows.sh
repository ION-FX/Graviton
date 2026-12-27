#!/bin/bash
# tools/build-windows.sh: builds Graviton for Windows for the download page: target/windows/graviton.exe, and its icon for
# the installer. Then tools/package-windows.sh packs it.
#
# Runs in Git Bash on Windows, and on Linux. Needs llvm-mingw (https://github.com/mstorsjo/llvm-mingw/releases, the one with
# ucrt) with its bin folder in PATH, and Rust's libraries: rustup target add x86_64-pc-windows-gnullvm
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
export CARGO_ENCODED_RUSTFLAGS=$(IFS=$'\x1f'; echo "${flags[*]}")
cargo build --release --target "$TARGET" --target-dir "$OUT/build"
cp "$OUT/build/$TARGET/release/graviton.exe" "$OUT/graviton.exe"
if grep -aqiF -e "$(path "$HOME")/" -e "$(cygpath -w "$HOME" 2> /dev/null || echo "$HOME/.")" "$OUT/graviton.exe"; then
  echo "$OUT/graviton.exe has paths of this computer in it." >&2; exit 1
fi
ls -l "$OUT/graviton.exe"
