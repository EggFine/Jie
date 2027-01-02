//! Gives the Windows program its icon, version and manifest, without extra tools for MSVC
//! and with the `windres` every MinGW has.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/jie.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let res = out.join("jie.res");
    std::fs::write(&res, resources()).unwrap();
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins={}", res.display());
        // Windows brings these in with the program, and what they need in turn. While it only
        // waits none of them has anything to do, so they come when they are first called.
        for lib in ["comdlg32", "winhttp", "propsys", "version", "oleaut32"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{lib}.dll");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        // Of the C runtime only the part that Windows lacks is built in (.cargo/config.toml).
        println!("cargo:rustc-link-arg-bins=/NODEFAULTLIB:libucrt.lib");
        println!("cargo:rustc-link-arg-bins=/DEFAULTLIB:ucrt.lib");
        return;
    }
    let obj = out.join("jie.o");
    let tool = format!("{}-w64-mingw32-windres", std::env::var("CARGO_CFG_TARGET_ARCH").unwrap());
    let done = [tool.as_str(), "windres"]
        .iter()
        .any(|t| std::process::Command::new(t).args(["-J", "res", "-O", "coff"]).arg(&res).arg(&obj).status().is_ok_and(|s| s.success()));
    if done {
        println!("cargo:rustc-link-arg-bins={}", obj.display());
    } else {
        println!("cargo:warning=windres not found: the program will have no icon");
    }
}

fn pad(v: &mut Vec<u8>) {
    while !v.len().is_multiple_of(4) {
        v.push(0);
    }
}

fn resources() -> Vec<u8> {
    let mut out = Vec::new();
    let mut add = |kind: u16, name: u16, data: &[u8]| {
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(32u32.to_le_bytes());
        for v in [0xFFFF, kind, 0xFFFF, name] {
            out.extend(u16::to_le_bytes(v));
        }
        out.extend([0; 6]);
        out.extend(0x0409u16.to_le_bytes());
        out.extend([0; 8]);
        out.extend(data);
        pad(&mut out);
    };
    add(0, 0, &[]);

    // An .ico keeps offsets where a program keeps numbers of icon resources.
    let ico = std::fs::read("../../assets/jie.ico").expect("assets/jie.ico");
    let n = ico[4] as usize;
    let mut group = ico[..6].to_vec();
    for i in 0..n {
        let e = &ico[6 + i * 16..22 + i * 16];
        let size = u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize;
        let at = u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize;
        add(3, i as u16 + 1, &ico[at..at + size]);
        group.extend(&e[..12]);
        group.extend((i as u16 + 1).to_le_bytes());
    }
    add(14, 1, &group);
    add(16, 1, &version());
    add(24, 1, MANIFEST.as_bytes());
    out
}

fn version() -> Vec<u8> {
    let text = std::env::var("CARGO_PKG_VERSION").unwrap();
    let v: Vec<u16> = text.split(['.', '-']).filter_map(|p| p.parse().ok()).chain([0; 4]).take(4).collect();
    // A block: total size, value size, is text, key, value, then the blocks inside.
    let block = |key: &str, value: &[u8], text: bool, inside: &[Vec<u8>]| -> Vec<u8> {
        let mut b = vec![0, 0];
        b.extend((if text { value.len() / 2 } else { value.len() } as u16).to_le_bytes());
        b.extend((text as u16).to_le_bytes());
        b.extend(key.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        pad(&mut b);
        b.extend(value);
        for i in inside {
            pad(&mut b);
            b.extend(i);
        }
        let n = b.len() as u16;
        b[..2].copy_from_slice(&n.to_le_bytes());
        b
    };
    let mut fixed = Vec::new();
    let (hi, lo) = ((v[0] as u32) << 16 | v[1] as u32, (v[2] as u32) << 16 | v[3] as u32);
    for x in [0xFEEF04BD, 0x10000, hi, lo, hi, lo, 0x3F, 0, 0x40004, 1, 0, 0, 0] {
        fixed.extend(u32::to_le_bytes(x));
    }
    let wide = |s: &str| -> Vec<u8> { s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() };
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "EggFine"),
        ("FileDescription", "Jie screenshot tool"),
        ("FileVersion", &text),
        ("InternalName", "jie"),
        ("LegalCopyright", "Copyright (c) 2027 EggFine"),
        ("OriginalFilename", "jie.exe"),
        ("ProductName", "Jie"),
        ("ProductVersion", &text),
    ]
    .iter()
    .map(|(k, v)| block(k, &wide(v), true, &[]))
    .collect();
    let table = block("040904B0", &[], true, &strings);
    let info = block("StringFileInfo", &[], true, &[table]);
    let lang = block("Translation", &[0x09, 0x04, 0xB0, 0x04], false, &[]);
    block("VS_VERSION_INFO", &fixed, false, &[info, block("VarFileInfo", &[], true, &[lang])])
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
  </windowsSettings></application>
</assembly>
"#;
