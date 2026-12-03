use std::{env, fs, path::PathBuf};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let numeric = version.replace('.', ",");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=windows-app-manifest.xml");
    let asset = |name: &str| {
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join(name)
            .display()
            .to_string()
            .replace('\\', "/")
    };
    let rc = format!(
        r#"
1 ICON "{}"
1 24 "{}"
1 VERSIONINFO
FILEVERSION {numeric},0
PRODUCTVERSION {numeric},0
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "MeterNest"
      VALUE "CompanyName", "MeterNest"
      VALUE "ProductName", "MeterNest"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#,
        asset("icons/icon.ico"),
        asset("windows-app-manifest.xml")
    );
    let file = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("meternest.rc");
    fs::write(&file, rc).expect("write Windows resources");
    embed_resource::compile(file, embed_resource::NONE)
        .manifest_required()
        .expect("compile Windows resources");
}
