//! The icon, the version resource and the manifest of rustyfiles-installer.exe, and the public key it checks downloads with.

fn main() {
    // key.pub: the 64 bytes of a P-256 public key in hex. The one in the tree is all zeros until the real key exists: a build with it
    // accepts nothing. A trial build names its own key file here.
    println!("cargo:rerun-if-env-changed=RF_SETUP_KEY");
    println!("cargo:rerun-if-env-changed=RF_SETUP_BASE");
    let here = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let key = std::env::var("RF_SETUP_KEY").map(Into::into).unwrap_or_else(|_| here.join("key.pub"));
    println!("cargo:rerun-if-changed={}", key.display());
    let hex = std::fs::read_to_string(&key).expect("read the public key");
    let hex = hex.trim();
    assert!(hex.len() == 128 && hex.bytes().all(|b| b.is_ascii_hexdigit()), "{} is not 64 bytes in hex", key.display());
    let bytes: Vec<u8> = (0..64).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()).collect();
    std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("key.bin"), bytes).expect("write key.bin");
    #[cfg(windows)]
    resources(&here);
}

#[cfg(windows)]
fn resources(here: &std::path::Path) {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ver = std::env::var("CARGO_PKG_VERSION").unwrap();
    let commas = format!("{},0", ver.replace('.', ","));
    let plain = |p: std::path::PathBuf| {
        println!("cargo:rerun-if-changed={}", p.display());
        p.display().to_string().replace('\\', "/")
    };
    let icon = plain(here.join("../rf-app/assets/rustyfiles.ico"));
    let manifest = plain(here.join("installer.manifest"));
    // (the code page line: see rf-launcher's build.rs)
    let rc = format!(
        "#pragma code_page(65001)\n1 ICON \"{icon}\"\n1 24 \"{manifest}\"\n1 VERSIONINFO\nFILEVERSION {commas}\nPRODUCTVERSION {commas}\nFILEOS 0x40004\nFILETYPE 0x1\nBEGIN\n  BLOCK \"StringFileInfo\"\n  BEGIN\n    BLOCK \"040904B0\"\n    BEGIN\n      VALUE \"CompanyName\", \"Gelen Medya\"\n      VALUE \"FileDescription\", \"rustyfiles installer\"\n      VALUE \"ProductName\", \"rustyfiles\"\n      VALUE \"FileVersion\", \"{ver}\"\n      VALUE \"ProductVersion\", \"{ver}\"\n      VALUE \"OriginalFilename\", \"rustyfiles-installer.exe\"\n      VALUE \"LegalCopyright\", \"MIT License\"\n    END\n  END\n  BLOCK \"VarFileInfo\"\n  BEGIN\n    VALUE \"Translation\", 0x0409, 0x04B0\n  END\nEND\n"
    );
    let path = out.join("installer.rc");
    std::fs::write(&path, rc).expect("write installer.rc");
    embed_resource::compile_for(&path, ["rustyfiles-installer"], embed_resource::NONE).manifest_required().expect("embed the installer's resources");
}
