//! Compiles QuickJS. The bindings in `src/bindings.rs` were made for 64-bit systems.
use std::{env, fs};

const FILES: [&str; 4] = ["libregexp", "libunicode", "quickjs", "dtoa"];

fn main() {
    println!("cargo:rerun-if-changed=quickjs");
    for v in ["GRAVITON_JS_ASAN", "GRAVITON_JS_COUNT", "GRAVITON_JS_COUNTED"] {
        println!("cargo:rerun-if-env-changed={v}");
    }
    let mut b = cc::Build::new();
    b.warnings(false).define("_GNU_SOURCE", None);
    // Windows 10. Headers without this know the functions of Windows 7.
    b.define("_WIN32_WINNT", "0x0A00");
    // Nobody replaces functions of the engine when the program starts, so it may inline its own.
    // Marks for the targets of indirect jumps cost time at every opcode, and protect nothing in a
    // program whose Rust parts have none.
    b.flag_if_supported("-fno-semantic-interposition").flag_if_supported("-fcf-protection=none");
    // Finds memory errors of the engine: `GRAVITON_JS_ASAN=1 cargo test`, with libasan preloaded.
    if env::var_os("GRAVITON_JS_ASAN").is_some() {
        b.flag("-fsanitize=address").flag("-fno-omit-frame-pointer");
    }
    // For tools/release.sh: the engine counts what runs, or is optimised with what was counted. `-dumpdir` names the
    // folder of the counts, and gives static functions the same names both times.
    if let Ok(dir) = env::var("GRAVITON_JS_COUNT") {
        for f in ["-fprofile-generate", "-fprofile-update=prefer-atomic", "-dumpdir", &format!("{dir}/")] {
            b.flag(f);
        }
    } else if let Ok(dir) = env::var("GRAVITON_JS_COUNTED") {
        println!("cargo:rerun-if-changed={dir}");
        let n = fs::read_dir(&dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|x| x == "gcda")).count();
        assert_eq!(n, FILES.len(), "files with counts in {dir}");
        // Threads that were still running at the end leave counts that do not quite add up. Parts that were never
        // reached are optimised as usual, not for size.
        for f in ["-fprofile-use", "-fprofile-correction", "-fprofile-partial-training", "-Werror=coverage-mismatch", "-dumpdir", &format!("{dir}/")] {
            b.flag(f);
        }
    }
    b.files(FILES.map(|f| format!("quickjs/{f}.c"))).compile("quickjs");
}
