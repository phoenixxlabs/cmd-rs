// Embeds the application manifest (long paths, no elevation, real Windows version) with the MSVC linker.
fn main() {
    embed_icon("docs/images/cmd-rs.ico");
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rerun-if-changed=cmd-rs.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}\\cmd-rs.manifest");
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
    let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("icon.res");
    std::fs::write(&output, res).expect("write icon resources");
    println!("cargo:rustc-link-arg={}", output.display());
}
