# Helping with Graviton

Reports of websites that do not work are as welcome as code. For those, and for wishes, there are
[forms](https://github.com/ION-FX/Graviton/issues/new/choose). A security hole does not belong there: see
[SECURITY.md](SECURITY.md).

For anything larger than a repair, please open an issue first, so that nobody builds what somebody else is
already building, or what does not fit. [What is missing](README.md#what-is-missing) is a good list to pick from.

## Build it

You need a recent stable Rust and a C compiler; there are no system libraries to install.

**Linux:**

```bash
cargo build --profile fast
./target/fast/graviton https://www.g2g.com/
```

**Windows**, 10 (1903) or newer, 64-bit. The compiler has to be Clang:
[llvm-mingw](https://github.com/mstorsjo/llvm-mingw/releases) (the one with `ucrt` and `x86_64` in its name), with its
`bin` folder in `PATH`.

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnullvm
$env:RUSTFLAGS = "-Ctarget-feature=+crt-static"
cargo +stable-x86_64-pc-windows-gnullvm build --profile fast
```

`--profile fast` is quicker to rebuild, and the one to work with; `--release` takes longer and makes the better program.
Which version of Rust the checks use is at the top of [build.yml](.github/workflows/build.yml).

A Graviton that you try things with is better kept away from your own tabs and logins: `--profile DIR` gives it another
folder.

## Test it

On Linux, some tests need FFmpeg, ALSA, OpenGL ES and fonts. On Ubuntu 24.04 these are:

```bash
sudo apt-get install ffmpeg libasound2t64 libegl1 libgles2 libgl1-mesa-dri fonts-dejavu fonts-liberation fonts-noto-color-emoji
```

Then the tests, and a page that checks the engine and has to end with `title: PASS`:

```bash
cargo test --profile fast --locked
python3 -m http.server 8000 --bind 127.0.0.1 --directory tests/pages &
./target/fast/graviton --headless http://127.0.0.1:8000/dom.html --wait 15000
```

On Windows, with `RUSTFLAGS` and `PATH` as above:

```powershell
cargo +stable-x86_64-pc-windows-gnullvm test --profile fast --locked
```

The checks also run a part of Clippy, only what is likely to be a mistake:

```bash
cargo clippy --profile fast --locked --all-targets -- -A clippy::all -D clippy::correctness -D clippy::suspicious
```

[Code](README.md#code) in the README says what is in which folder, and how to look into a page without a window
(`--headless`, `--ui`, `GRAVITON_LOG`).

## Send it in

1. Make a branch, in a fork of your own or in this repository if you may write to it.
2. Open a pull request to `main`. One subject for each is easier to look at than several at once.
3. The workflow tests it on Linux and Windows, builds the packages, and installs them on six Linux systems and on Windows.
   All of that has to be green, except for macOS, where a computer is not always free, and the known holes in dependencies,
   where a new one can turn up that has nothing to do with your change. If this is your first pull request, somebody may
   have to start the workflow for you. It does not start while there is a conflict with `main`, and for a branch without a
   pull request only by hand: Actions, Build, "Run workflow".
4. Somebody else looks at it before it is merged. Changes to updates, the key for releases, `tools` and `.github` need
   ION-FX, as whatever is in there ends up on the computers of everybody who has Graviton.

If a repaired bug can be tested, please add a test that fails without the repair. What you could not try, such as another
system, is worth a line in the pull request.

## How the code is written

- Comments are plain English sentences. They say why something is as it is, not what the next line does.
- Every new `unsafe` has a comment above it that begins with `// SAFETY:` and says why it is allowed. Some older ones
  do not have one yet.
- **Do not run `cargo fmt`**, and switch it off in your editor for this folder. Some lines are long on purpose, and it would
  change nearly every file.
- New dependencies are rare, and need a permissive license. If one is added or gets another version,
  [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt) has to say so as well.
- Changes to the C code in `third_party` are marked with `graviton:` and listed in
  [its README](third_party/README.md).
- A commit begins with a line that says what is different now. Why, and what to know about it, comes below.

What you send in is under the same license as the rest, [Apache-2.0](LICENSE).

## How a release is made

1. A pull request raises the version in `Cargo.toml`. Any build then changes `Cargo.lock` too, and both have to be in it.
2. When that is merged, the commit on `main` gets a tag with the same version, such as `v0.2.4`.
3. The workflow tests and builds that commit, and puts the files on the download page. It stops if the tag and
   `Cargo.toml` do not agree. For the files, it has GitHub attest that this workflow has built them from that commit. The
   release is not the latest one yet, and no Graviton takes it.
4. ION-FX looks at what the tag points to, checks that commit out, and runs `tools/sign-release.sh`. That stops if it is
   run from another commit than the one of the tag, or if GitHub does not attest for a file of the release that the
   workflow has built it from that commit. Then it signs the lists that every Graviton looks for, and makes the release
   the latest one. From then on they all update to it.

The key for the last step is only on the computer of ION-FX. It is not on GitHub, not in the workflow and not in this
repository, and has to stay that way: whoever has it can give a program to everybody who uses Graviton.
