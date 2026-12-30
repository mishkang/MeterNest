#[cfg(target_os = "macos")]
mod dmg;
#[cfg(target_os = "macos")]
mod keychain;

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
    fs::create_dir_all(root().join("ui/runtime/assets"))?;
    fs::copy(root().join("ui/assets/tibo-sottiaux.png"), root().join("ui/runtime/assets/tibo-sottiaux.png"))?;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MacArch {
    Apple,
    Intel,
}

impl MacArch {
    fn targets(command: &str) -> &'static [Self] {
        match command {
            "mac" => &[Self::Apple],
            "mac-intel" => &[Self::Intel],
            "mac-all" => &[Self::Apple, Self::Intel],
            _ => &[],
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Apple => "arm64",
            Self::Intel => "x86_64",
        }
    }

    fn cargo_target(self, host: &str) -> Option<&'static str> {
        match self {
            Self::Apple if host == "aarch64" => None,
            Self::Apple => Some("aarch64-apple-darwin"),
            Self::Intel => Some("x86_64-apple-darwin"),
        }
    }

    fn dmg_name(self, version: &str) -> String {
        format!("MeterNest_{version}_{}.dmg", self.name())
    }
}

#[cfg(target_os = "macos")]
fn build_mac(targets: &[MacArch], bump_version: bool) -> Result<()> {
    let identity = dmg::signing_identity()?;
    if bump_version {
        bump()?;
    }
    let version = package_version()?;
    build_ui()?;
    let output = release()?;
    for &arch in targets {
        let helper = keychain::prepare(arch, &identity)?;
        let mut build = cargo();
        build.env_remove("METERNEST_VAULT_HELPER_SHA256");
        if let Some(helper) = &helper {
            build.env("METERNEST_VAULT_HELPER_SHA256", &helper.hash);
        }
        build.env("MACOSX_DEPLOYMENT_TARGET", "13.0").args([
            "build", "--locked", "--release", "-p", "meternest", "-p", "meternest-wake-helper",
        ]);
        let mut directory = target_directory();
        if let Some(target) = arch.cargo_target(std::env::consts::ARCH) {
            build.args(["--target", target]);
            directory.push(target);
        }
        execute(&mut build)?;
        dmg::build(&directory.join("release"), &output, &version, arch, &identity, helper.as_ref())?;
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn build_mac(_: &[MacArch], _: bool) -> Result<()> {
    Err("Build the DMG on macOS".into())
}

fn bump_requested(args: &[&str]) -> bool {
    matches!(args, [_, "--bump"])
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
        [cmd] | [cmd, "--bump" | "--no-bump"] if !MacArch::targets(cmd).is_empty() => {
            build_mac(MacArch::targets(cmd), bump_requested(&values))
        }
        _ => Err("Usage: cargo run -p xtask -- <ui|prepare|dev|mac|mac-intel|mac-all> [--bump|--no-bump]".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_version_changes_only_on_explicit_bump() {
        for command in ["mac", "mac-intel", "mac-all"] {
            assert!(!bump_requested(&[command]));
            assert!(!bump_requested(&[command, "--no-bump"]));
            assert!(bump_requested(&[command, "--bump"]));
        }
    }

    #[test]
    fn mac_commands_keep_distinct_packages() {
        use MacArch::*;
        assert_eq!(MacArch::targets("mac"), &[Apple]);
        assert_eq!(MacArch::targets("mac-intel"), &[Intel]);
        assert_eq!(MacArch::targets("mac-all"), &[Apple, Intel]);
        assert_eq!(Apple.dmg_name("1.0.1"), "MeterNest_1.0.1_arm64.dmg");
        assert_eq!(Intel.dmg_name("1.0.1"), "MeterNest_1.0.1_x86_64.dmg");
    }

    #[test]
    fn preserve_native_apple_build_and_isolate_cross_builds() {
        use MacArch::*;
        assert_eq!(Apple.cargo_target("aarch64"), None);
        assert_eq!(Apple.cargo_target("x86_64"), Some("aarch64-apple-darwin"));
        for host in ["aarch64", "x86_64"] {
            assert_eq!(Intel.cargo_target(host), Some("x86_64-apple-darwin"));
        }
    }

    #[test]
    fn version_bump_carries_into_the_next_decimal_place() {
        assert_eq!(increment("0.9.1").unwrap(), "0.9.2");
        assert_eq!(increment("0.9.9").unwrap(), "1.0.0");
    }
}
