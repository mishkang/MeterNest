#[cfg(target_os = "macos")]
mod dmg;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn execute(command: &mut Command) -> Result<()> {
    if !command.status()?.success() {
        return Err(format!("Command failed: {command:?}").into());
    }
    Ok(())
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
}

fn cargo() -> Command {
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.current_dir(root());
    command
}

fn target_directory() -> PathBuf {
    match std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from) {
        Some(path) if path.is_absolute() => path,
        Some(path) => root().join(path),
        None => root().join("target"),
    }
}

fn build_ui() -> Result<()> {
    execute(cargo().args([
        "build",
        "--locked",
        "--profile",
        "wasm-release",
        "-p",
        "meternest-ui",
        "--target",
        "wasm32-unknown-unknown",
    ]))?;
    let bindgen =
        std::env::var_os("METERNEST_WASM_BINDGEN").unwrap_or_else(|| "wasm-bindgen".into());
    execute(
        Command::new(bindgen)
            .current_dir(root())
            .args([
                "--target",
                "web",
                "--no-typescript",
                "--out-dir",
                "ui/runtime",
                "--out-name",
                "meternest_ui",
            ])
            .arg(target_directory().join("wasm32-unknown-unknown/wasm-release/meternest_ui.wasm")),
    )
}

const VERSION_FILE: &str = "app/Cargo.toml";

fn package_version() -> Result<String> {
    let manifest = fs::read_to_string(root().join(VERSION_FILE))?;
    manifest
        .lines()
        .find_map(|line| {
            line.strip_prefix("version = \"")
                .and_then(|version| version.strip_suffix('"'))
                .map(str::to_owned)
        })
        .ok_or_else(|| "Missing application version".into())
}

fn increment(version: &str) -> Result<String> {
    let pieces: Vec<u32> = version
        .split('.')
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()?;
    let [major, minor, patch]: [u32; 3] = pieces
        .try_into()
        .map_err(|_| "Expected major.minor.patch")?;
    let next = major
        .checked_mul(100)
        .and_then(|n| n.checked_add(minor.checked_mul(10)?))
        .and_then(|n| n.checked_add(patch))
        .and_then(|n| n.checked_add(1))
        .ok_or("Version overflow")?;
    Ok(format!("{}.{}.{}", next / 100, next / 10 % 10, next % 10))
}

fn bump() -> Result<()> {
    let old = package_version()?;
    let new = increment(&old)?;
    let manifest = root().join(VERSION_FILE);
    let lockfile = root().join("Cargo.lock");
    let manifest_contents = fs::read_to_string(&manifest)?;
    let lock_contents = fs::read_to_string(&lockfile)?;
    let old_entry = format!("version = \"{old}\"");
    let new_entry = format!("version = \"{new}\"");
    let lock_prefix = "name = \"meternest\"\n";
    if !lock_contents.contains(&format!("{lock_prefix}{old_entry}")) {
        return Err("Missing MeterNest version in Cargo.lock".into());
    }
    fs::write(
        &manifest,
        manifest_contents.replacen(&old_entry, &new_entry, 1),
    )?;
    if let Err(error) = fs::write(
        &lockfile,
        lock_contents.replacen(
            &format!("{lock_prefix}{old_entry}"),
            &format!("{lock_prefix}{new_entry}"),
            1,
        ),
    ) {
        fs::write(manifest, manifest_contents)?;
        return Err(error.into());
    }
    println!("Version {old} → {new}");
    Ok(())
}

fn release() -> Result<PathBuf> {
    let directory = root().join("release");
    fs::create_dir_all(&directory)?;
    Ok(directory)
}

fn build_windows() -> Result<()> {
    build_ui()?;
    const TARGET: &str = "x86_64-pc-windows-msvc";
    let mut command = cargo();
    if !cfg!(target_os = "windows") || std::env::var_os("METERNEST_WINDOWS_RUNNER").is_some() {
        command.arg("xwin");
    }
    execute(command.args([
        "build",
        "--locked",
        "--release",
        "--target",
        TARGET,
        "-p",
        "meternest",
    ]))?;
    let version = package_version()?;
    let stage = target_directory().join(TARGET).join("release");
    let package = stage.join(format!("MeterNest_{version}_x64-setup.exe"));
    let make_nsis = std::env::var_os("METERNEST_MAKENSIS").unwrap_or_else(|| "makensis".into());
    execute(
        Command::new(make_nsis)
            .current_dir(root())
            .arg(format!("-DPRODUCT_VERSION={version}"))
            .arg(format!(
                "-DAPP_BINARY={}",
                stage.join("meternest.exe").display()
            ))
            .arg(format!(
                "-DAPP_ICON={}",
                root().join("app/icons/icon.ico").display()
            ))
            .arg(format!("-DINSTALLER={}", package.display()))
            .arg(root().join("xtask/assets/windows.nsi")),
    )?;
    let destination = release()?.join(package.file_name().ok_or("Missing installer name")?);
    fs::copy(package, &destination)?;
    println!("{}", destination.display());
    Ok(())
}

#[cfg(target_os = "macos")]
fn build_mac(bump_version: bool) -> Result<()> {
    if !cfg!(target_arch = "aarch64") {
        return Err("Apple Silicon required for the arm64 DMG".into());
    }
    if bump_version {
        bump()?;
    }
    build_ui()?;
    execute(cargo().env("MACOSX_DEPLOYMENT_TARGET", "13.0").args([
        "build",
        "--locked",
        "--release",
        "-p",
        "meternest",
        "-p",
        "meternest-wake-helper",
    ]))?;
    dmg::build(
        &target_directory().join("release"),
        &release()?,
        &package_version()?,
    )
}

#[cfg(not(target_os = "macos"))]
fn build_mac(_: bool) -> Result<()> {
    Err("Build the DMG on macOS".into())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let values: Vec<_> = args.iter().map(String::as_str).collect();
    match values.as_slice() {
        ["ui"] => build_ui(),
        ["prepare"] => build_ui(),
        ["dev"] => {
            build_ui()?;
            execute(cargo().args(["run", "--locked", "-p", "meternest"]))
        }
        ["mac"] => build_mac(false),
        ["mac", "--bump"] => build_mac(true),
        ["win"] => build_windows(),
        _ => Err("Usage: cargo run -p xtask -- <ui|prepare|dev|mac [--bump]|win>".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_bump_carries_into_the_next_decimal_place() {
        assert_eq!(increment("0.9.1").unwrap(), "0.9.2");
        assert_eq!(increment("0.9.9").unwrap(), "1.0.0");
    }
}
