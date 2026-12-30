use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=assets/logo.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let name = env!("CARGO_PKG_DESCRIPTION");
    let version = env!("CARGO_PKG_VERSION");
    let exe = concat!(env!("CARGO_PKG_NAME"), ".exe");
    let version_parts = concat!(
        env!("CARGO_PKG_VERSION_MAJOR"),
        ",",
        env!("CARGO_PKG_VERSION_MINOR"),
        ",",
        env!("CARGO_PKG_VERSION_PATCH"),
        ",0"
    );
    let icon = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/logo.ico")
        .display()
        .to_string()
        .replace('\\', "/");
    let resource = format!(
        r#"
#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {version_parts}
PRODUCTVERSION {version_parts}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "FileDescription", "{name}\0"
            VALUE "ProductName", "{name}\0"
            VALUE "FileVersion", "{version}\0"
            VALUE "ProductVersion", "{version}\0"
            VALUE "InternalName", "catandfish\0"
            VALUE "OriginalFilename", "{exe}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );
    let path = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"))
        .join("catandfish.rc");
    fs::write(&path, resource).expect("write Windows version resource");
    embed_resource::compile(&path, embed_resource::NONE)
        .manifest_required()
        .expect("compile Windows version resource");
}
