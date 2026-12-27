//! Gives the program for Windows its icon, its version and a manifest. That is a section with a tree of
//! resources in an object file; writing it here needs no tool besides the linker.
#[path = "src/shell/icon.rs"]
mod icon;

/// What Windows has to know before the program runs.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
  </windowsSettings></application>
</assembly>
"#;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/shell/icon.rs");
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    if var("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    // The kind of processor, and how its object files ask for an address counted from the start of the program.
    let (machine, kind) = match var("CARGO_CFG_TARGET_ARCH").as_str() {
        "x86_64" => (0x8664u16, 3u16),
        "aarch64" => (0xaa64, 2),
        other => {
            println!("cargo:warning=no icon for {other}");
            return;
        }
    };
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 256];
    let mut group = [0u16, 1, sizes.len() as u16].map(u16::to_le_bytes).concat();
    // Kind of resource, its number and what is in it, in order.
    let mut l: Vec<(u32, u32, Vec<u8>)> = vec![];
    // The same as a file, for the installer.
    let (mut file, mut rest) = (group.clone(), vec![]);
    for (i, n) in sizes.into_iter().enumerate() {
        let b = picture(n);
        group.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        group.extend((b.len() as u32).to_le_bytes());
        file.extend(&group[group.len() - 12..]);
        file.extend(((6 + 16 * sizes.len() + rest.len()) as u32).to_le_bytes());
        rest.extend(&b);
        group.extend((i as u16 + 1).to_le_bytes());
        l.push((3, i as u32 + 1, b));
    }
    println!("cargo:rerun-if-env-changed=GRAVITON_ICON");
    if let Ok(to) = std::env::var("GRAVITON_ICON") {
        println!("cargo:rerun-if-changed={to}");
        std::fs::write(&to, [file, rest].concat()).unwrap();
    }
    l.push((14, 1, group));
    l.push((16, 1, version(&var("CARGO_PKG_VERSION"))));
    l.push((24, 1, MANIFEST.into()));
    let to = std::path::Path::new(&var("OUT_DIR")).join("resources.o");
    std::fs::write(&to, object(machine, kind, &l)).unwrap();
    println!("cargo:rustc-link-arg={}", to.display());
}

/// A picture of an icon: a bitmap from the bottom to the top, and an empty mask, which alpha has replaced.
fn picture(n: u32) -> Vec<u8> {
    let mut b = [40, n, n * 2, 1 | 32 << 16, 0, n * n * 4, 0, 0, 0, 0].map(u32::to_le_bytes).concat();
    icon::icon(n).chunks(n as usize).rev().flatten().for_each(|p| b.extend(p.to_le_bytes()));
    b.resize(b.len() + (n.div_ceil(32) * 4 * n) as usize, 0);
    b
}

/// `VS_VERSIONINFO`: blocks in blocks, each with its length, the length of its value, whether that is text,
/// and its name.
fn version(v: &str) -> Vec<u8> {
    fn block(name: &str, text: bool, value: &[u8], inner: &[Vec<u8>]) -> Vec<u8> {
        let even = |b: &mut Vec<u8>| b.resize(b.len().next_multiple_of(4), 0);
        let n = if text { value.len() / 2 } else { value.len() };
        let mut b = [0, n as u16, text as u16].map(u16::to_le_bytes).concat();
        b.extend(utf16(name));
        even(&mut b);
        b.extend(value);
        for i in inner {
            even(&mut b);
            b.extend(i);
        }
        let n = b.len() as u16;
        b[..2].copy_from_slice(&n.to_le_bytes());
        b
    }
    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }
    let n: Vec<u32> = v.split(['.', '-']).map(|x| x.parse().unwrap_or(0)).chain([0; 4]).take(4).collect();
    let (hi, lo) = (n[0] << 16 | n[1], n[2] << 16);
    let fixed = [0xfeef_04bd, 0x10000, hi, lo, hi, lo, 0x3f, 0, 0x40004, 1, 0, 0, 0].map(u32::to_le_bytes).concat();
    let texts = [("CompanyName", "ION-FX"), ("FileDescription", "Graviton"), ("FileVersion", v), ("InternalName", "graviton"), ("LegalCopyright", "Apache License 2.0"), ("OriginalFilename", "graviton.exe"), ("ProductName", "Graviton"), ("ProductVersion", v)];
    let texts: Vec<_> = texts.iter().map(|(k, v)| block(k, true, &utf16(v), &[])).collect();
    block("VS_VERSION_INFO", false, &fixed, &[
        block("StringFileInfo", true, &[], &[block("040904b0", true, &[], &texts)]),
        block("VarFileInfo", true, &[], &[block("Translation", false, &[9, 4, 0xb0, 4], &[])]),
    ])
}

/// An object file with nothing but the section `.rsrc`: folders for the kinds, in them one for each number,
/// in that one for the language, and then the data.
fn object(machine: u16, kind: u16, l: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    const FOLDER: u32 = 1 << 31;
    let folder = |entries: &[(u32, u32)]| {
        let mut b = [0u8; 12].to_vec();
        b.extend([0, entries.len() as u16].map(u16::to_le_bytes).concat());
        entries.iter().for_each(|e| b.extend([e.0, e.1].map(u32::to_le_bytes).concat()));
        b
    };
    let mut kinds: Vec<u32> = l.iter().map(|r| r.0).collect();
    kinds.dedup();
    let numbers = 16 + 8 * kinds.len();
    let languages = numbers + 16 * kinds.len() + 8 * l.len();
    let entries = languages + 24 * l.len();
    let mut data = entries + 16 * l.len();
    let (mut at, mut no, mut top) = (numbers, 0, vec![]);
    let (mut second, mut third, mut fourth, mut rest, mut asks) = (vec![], vec![], vec![], vec![], vec![]);
    for k in kinds {
        top.push((k, FOLDER | at as u32));
        let mut in_kind = vec![];
        for r in l.iter().filter(|r| r.0 == k) {
            in_kind.push((r.1, FOLDER | (languages + 24 * no) as u32));
            // American English, which is what programs without a translation use.
            third.extend(folder(&[(0x409, (entries + 16 * no) as u32)]));
            asks.push((entries + 16 * no) as u32);
            fourth.extend([data as u32, r.2.len() as u32, 0, 0].map(u32::to_le_bytes).concat());
            rest.extend(&r.2);
            rest.resize(rest.len().next_multiple_of(8), 0);
            data = entries + 16 * l.len() + rest.len();
            no += 1;
        }
        second.extend(folder(&in_kind));
        at = numbers + second.len();
    }
    let body = [folder(&top), second, third, fourth, rest].concat();

    let relocations = 60 + body.len();
    let symbols = relocations + 10 * asks.len();
    let mut o = [machine, 1].map(u16::to_le_bytes).concat();
    o.extend([0, symbols as u32, 1, 0].map(u32::to_le_bytes).concat());
    o.extend(b".rsrc\0\0\0");
    o.extend([0, 0, body.len() as u32, 60, relocations as u32, 0, asks.len() as u32, 0x4030_0040].map(u32::to_le_bytes).concat());
    o.extend(body);
    for a in asks {
        o.extend(a.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(kind.to_le_bytes());
    }
    // One symbol, for the section itself, and an empty table of long names.
    o.extend(b".rsrc\0\0\0\0\0\0\0\x01\0\0\0\x03\0");
    o.extend(4u32.to_le_bytes());
    o
}
