// Gives the Windows program its icon, which Explorer, the task bar and the
// installer show. Other systems take the picture from the program itself.
use std::{env, fs, path::Path, process::Command};
const ICON: &str = "packaging/icon.ico";
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON}");
    let var = |name| env::var(name).unwrap_or_default();
    if var("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    let out = var("OUT_DIR");
    let res = Path::new(&out).join("icon.res");
    fs::write(&res, resources(&fs::read(ICON).unwrap())).unwrap();
    if var("CARGO_CFG_TARGET_ENV") == "msvc" {
        // The linker of Microsoft reads resource files.
        println!("cargo:rustc-link-arg-bins={}", res.display());
        // Libraries come from the folder of Windows only, even those that it
        // loads before the program can ask for this. See src/system.rs.
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        return;
    }
    gnu_icon(Path::new(&out), &res, &var("CARGO_CFG_TARGET_ARCH"));
}

/// GNU requires the resource to be wrapped in an object file.
fn gnu_icon(out: &Path, res: &Path, arch: &str) {
    let object = out.join("icon.o");
    let tools = [format!("{arch}-w64-mingw32-windres"), "windres".into()];
    let made = tools.iter().any(|tool| {
        let mut c = Command::new(tool);
        c.args(["-J", "res", "-O", "coff", "-i"]).arg(res);
        c.arg("-o").arg(&object).status().is_ok_and(|s| s.success())
    });
    if made {
        println!("cargo:rustc-link-arg-bins={}", object.display())
    } else {
        println!("cargo:warning=windres is missing, so the program has no icon")
    }
}
/// A resource file with every size of the icon and the group that lists them.
fn resources(ico: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    // An empty resource marks the format.
    put(&mut out, 0, 0, &[]);
    let count = ico[4] as usize;
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let e = &ico[6 + 16 * i..][..16];
        let word = |at: usize| u32::from_le_bytes(e[at..at + 4].try_into().unwrap()) as usize;
        let id = i as u16 + 1;
        put(&mut out, 3, id, &ico[word(12)..][..word(8)]);
        group.extend_from_slice(&e[..12]);
        group.extend_from_slice(&id.to_le_bytes())
    }
    put(&mut out, 14, 1, &group);
    out
}
fn put(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    for v in [0xffff, kind, 0xffff, id] {
        out.extend_from_slice(&v.to_le_bytes())
    }
    // Version, flags, neutral language and two more versions.
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&if kind > 0 { 0x1010u16 } else { 0 }.to_le_bytes());
    out.extend_from_slice(&[0; 10]);
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(4), 0)
}
