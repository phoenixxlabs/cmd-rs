// Embeds the application manifest (long paths, no elevation, real Windows version) with the MSVC linker.
fn main() {
    embed_icon("docs/images/cmd-rs.ico");
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rerun-if-changed=cmd-rs.manifest");
    // Batch files call each other, and commands nest, on the main thread: Windows' default of 1 MB holds
    // fewer levels than cmd.exe manages. Only what is used is ever committed.
    println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}\\cmd-rs.manifest");
    // Load the DLLs linked at startup from System32 only, not from the folder of a portable copy.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
}

// Emit the integer-ID subset of Win32 .res directly, so a build requires
// neither a resource compiler on PATH nor an additional Cargo dependency.
fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    for word in [data.len() as u32, 32, (kind as u32) << 16 | 0xffff, (id as u32) << 16 | 0xffff, 0, 0, 0, 0] {
        out.extend(word.to_le_bytes());
    }
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

fn embed_icon(path: &str) {
    println!("cargo:rerun-if-changed={path}");
    let ico = std::fs::read(path).expect("read application icon");
    assert_eq!(&ico[..4], &[0, 0, 1, 0]);
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    assert!(count > 0);
    let mut res = Vec::new();
    resource(&mut res, 0, 0, &[]);
    let mut group = ico[..6].to_vec();
    // RT_GROUP_ICON stores a resource ID in place of each ICO file offset.
    for id in 1..=count {
        let entry = &ico[6 + usize::from(id - 1) * 16..];
        let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let start = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        resource(&mut res, 3, id, &ico[start..start + len]);
        group.extend(&entry[..12]);
        group.extend(id.to_le_bytes());
    }
    resource(&mut res, 14, 1, &group);
    resource(&mut res, 16, 1, &version_info("cmd-rs"));
    let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("icon.res");
    std::fs::write(&output, res).expect("write icon resources");
    println!("cargo:rustc-link-arg={}", output.display());
}

// Version resources use byte lengths for binary data and UTF-16 code units
// for strings. Every value and nested block starts on a DWORD boundary.
fn version_info(name: &str) -> Vec<u8> {
    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }
    fn block(key: &str, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
        let len = if text { value.len() / 2 } else { value.len() };
        let mut out = vec![0, 0];
        out.extend(u16::try_from(len).unwrap().to_le_bytes());
        out.extend(u16::from(text).to_le_bytes());
        out.extend(wide(key));
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(value);
        for child in children {
            out.resize(out.len().next_multiple_of(4), 0);
            out.extend(child);
        }
        let total = u16::try_from(out.len()).unwrap();
        out[..2].copy_from_slice(&total.to_le_bytes());
        out
    }

    let package = env!("CARGO_PKG_NAME");
    let version = env!("CARGO_PKG_VERSION");
    let component = |s: &str| u32::from(s.parse::<u16>().unwrap());
    let high = component(env!("CARGO_PKG_VERSION_MAJOR")) << 16 | component(env!("CARGO_PKG_VERSION_MINOR"));
    let low = component(env!("CARGO_PKG_VERSION_PATCH")) << 16;
    let fixed: Vec<_> =
        [0xfeef04bd, 0x10000, high, low, high, low, 0x3f, 0, 0x40004, 1, 0, 0, 0].into_iter().flat_map(u32::to_le_bytes).collect();
    let filename = format!("{package}.exe");
    let fields = [
        ("CompanyName", "PhoenixxLabs"),
        ("FileDescription", name),
        ("FileVersion", version),
        ("InternalName", package),
        ("OriginalFilename", &filename),
        ("ProductName", name),
        ("ProductVersion", version),
    ]
    .map(|(key, s)| block(key, true, &wide(s), &[]));
    let table = block("040904B0", true, &[], &fields);
    let strings = block("StringFileInfo", true, &[], &[table]);
    let translation = block("Translation", false, &[9, 4, 0xb0, 4], &[]);
    let vars = block("VarFileInfo", true, &[], &[translation]);
    block("VS_VERSION_INFO", false, &fixed, &[strings, vars])
}
