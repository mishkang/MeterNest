use super::{execute, root, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub const NAME: &str = "meternest-keychain-helper";
const ID: &str = "com.meternest.desktop.keychain-helper";

fn digest(path: &Path) -> Result<String> {
    let output = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .arg(path)
        .output()?;
    let hash = std::str::from_utf8(&output.stdout)?
        .split_whitespace()
        .next()
        .unwrap_or("");
    if !output.status.success() || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("Unable to hash keychain helper".into());
    }
    Ok(hash.to_string())
}

pub struct Helper {
    path: PathBuf,
    pub hash: String,
}

impl Helper {
    pub fn install(&self, dir: &Path) -> Result<()> {
        let path = dir.join(NAME);
        fs::copy(&self.path, &path)?;
        if digest(&path)? != self.hash {
            return Err("Keychain helper changed during build".into());
        }
        Ok(())
    }
}

// Reuse the signed bytes across app releases. Bump the cache revision if
// compiler flags or the helper's signing policy change.
pub fn prepare(arch: super::MacArch, identity: &str) -> Result<Option<Helper>> {
    if identity == "-" {
        return Ok(None);
    }
    let source = root().join("keychain-helper/main.m");
    let directory = super::target_directory()
        .join("keychain-helper/v1")
        .join(identity)
        .join(arch.name())
        .join(digest(&source)?);
    fs::create_dir_all(&directory)?;
    let path = directory.join(NAME);
    if !path.exists() {
        let temp = directory.join(format!("build-{}", std::process::id()));
        execute(
            Command::new("/usr/bin/clang")
                .args([
                    "-arch",
                    arch.name(),
                    "-mmacosx-version-min=13.0",
                    "-Os",
                    "-fobjc-arc",
                    "-Wno-deprecated-declarations",
                    "-framework",
                    "Security",
                    "-framework",
                    "Foundation",
                ])
                .arg(format!(r#"-DSIGNER="{identity}""#))
                .arg(source)
                .arg("-o")
                .arg(&temp),
        )?;
        execute(
            Command::new("/usr/bin/codesign")
                .args([
                    "--force",
                    "--sign",
                    identity,
                    "--timestamp=none",
                    "--options",
                    "runtime",
                    "--identifier",
                    ID,
                ])
                .arg(&temp),
        )?;
        fs::rename(temp, &path)?;
    }
    let requirement = format!(r#"=identifier "{ID}" and certificate leaf = H"{identity}""#);
    execute(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "-R", &requirement])
            .arg(&path),
    )?;
    execute(
        Command::new("/usr/bin/lipo")
            .arg(&path)
            .args(["-verify_arch", arch.name()]),
    )?;
    Ok(Some(Helper {
        hash: digest(&path)?,
        path,
    }))
}
