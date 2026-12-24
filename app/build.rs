//! Embeds assets/theatr.ico (rendered by assets/render_icon.py) in the exe.
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/theatr.ico");
    println!("cargo:rerun-if-env-changed=WINDRES");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let res = out.join("icon.res");
    std::fs::write(&res, resource(include_bytes!("assets/theatr.ico"))).unwrap();
    // link.exe takes a .res as it is; GNU ld needs it as a COFF object.
    let input = if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        res
    } else {
        let object = out.join("icon.o");
        let windres = std::env::var("WINDRES").unwrap_or_else(|_| "windres".into());
        let done = Command::new(windres).args(["-J", "res", "-O", "coff"]).arg(&res).arg(&object).status();
        if !done.is_ok_and(|s| s.success()) {
            println!("cargo:warning=windres not found: the exe has no embedded icon");
            return;
        }
        object
    };
    println!("cargo:rustc-link-arg-bins={}", input.display());
}

/// The .ico's images as a compiled resource (.res): RT_ICONs and their group.
fn resource(ico: &[u8]) -> Vec<u8> {
    fn entry(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(32u32.to_le_bytes()); // header size
        for v in [0xFFFF, kind, 0xFFFF, id, 0, 0, 0x1030, 0x0409, 0, 0, 0, 0] {
            out.extend(u16::to_le_bytes(v));
        }
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let mut out = vec![0, 0, 0, 0, 32, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0];
    out.resize(32, 0);
    let mut group = ico[..6].to_vec();
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    for i in 0..count {
        let e = &ico[6 + 16 * i as usize..][..16];
        let word = |at: usize| u32::from_le_bytes(e[at..at + 4].try_into().unwrap()) as usize;
        entry(&mut out, 3, i + 1, &ico[word(12)..][..word(8)]); // RT_ICON
        group.extend(&e[..12]); // as in the file, with an id instead of an offset
        group.extend((i + 1).to_le_bytes());
    }
    entry(&mut out, 14, 1, &group); // RT_GROUP_ICON
    out
}
