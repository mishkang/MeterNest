use super::{execute, root, Result};
use std::ffi::{CString, OsStr};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct Scratch(PathBuf);
impl Scratch {
    fn create(in_directory: &Path) -> Result<Self> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = in_directory.join(format!(".meternest-dmg-{}-{now}", std::process::id()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn supports_folder_image(help: &str) -> bool {
    ["--format", "RAW", "UDZO", "--volumeName"]
        .iter()
        .all(|option| help.contains(option))
}

fn image_log(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .split(['\r', '\n'])
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .map(|line| match line.strip_suffix(".dmg created") {
            Some(path) => format!("created: {path}.dmg"), // BuildDesk progress marker
            None => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Clone, Copy)]
enum Backend {
    Diskutil,
    Hdiutil,
}

impl Backend {
    fn detect() -> Self {
        let help = |args: &[&str]| {
            Command::new("/usr/sbin/diskutil")
                .args(args)
                .arg("--help")
                .output()
                .ok()
                .filter(|out| out.status.success())
                .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
                .unwrap_or_default()
        };
        let attach = help(&["image", "attach"]);
        if supports_folder_image(&help(&["image", "create", "from"]))
            && attach.contains("--mountOptions")
            && attach.contains("--mountPoint")
        {
            Self::Diskutil
        } else {
            Self::Hdiutil
        }
    }

    fn command(self) -> Command {
        match self {
            Self::Diskutil => Command::new("/usr/sbin/diskutil"),
            Self::Hdiutil => Command::new("/usr/bin/hdiutil"),
        }
    }

    fn image(self, src: &Path, dest: &Path, writable: bool) -> Result<()> {
        let mut cmd = self.command();
        match (self, writable) {
            (Self::Diskutil, true) => cmd
                .args([
                    "image",
                    "create",
                    "from",
                    "--format",
                    "RAW",
                    "--volumeName",
                    "MeterNest",
                ])
                .arg(src),
            (Self::Diskutil, false) => cmd
                .args(["image", "create", "from", "--format", "UDZO"])
                .arg(src),
            (Self::Hdiutil, true) => cmd
                .args([
                    "create",
                    "-volname",
                    "MeterNest",
                    "-format",
                    "UDRW",
                    "-fs",
                    "HFS+",
                    "-srcfolder",
                ])
                .arg(src),
            (Self::Hdiutil, false) => cmd.arg("convert").arg(src).args(["-format", "UDZO", "-o"]),
        };
        run_image(cmd.arg(dest))
    }

    fn eject(self, mount: &Path) -> Result<()> {
        let action = match self {
            Self::Diskutil => "eject",
            Self::Hdiutil => "detach",
        };
        run_image(self.command().arg(action).arg(mount))
    }
}

// Folder imports omit .DS_Store. Write Finder metadata on the actual volume.
// Keep the mount point outside Scratch so cleanup never traverses a live mount.
fn create_image(volume: &Path, package: &Path) -> Result<()> {
    let backend = Backend::detect();
    let scratch = Scratch::create(package.parent().ok_or("Invalid DMG path")?)?;
    let writable = scratch.0.join("writable.dmg");
    backend.image(volume, &writable, true)?;
    let mount = std::env::temp_dir().join(scratch.0.file_name().unwrap());
    fs::create_dir(&mount)?;
    let mut attach = backend.command();
    match backend {
        Backend::Diskutil => attach
            .args([
                "image",
                "attach",
                "--mountOptions",
                "nobrowse",
                "--mountPoint",
            ])
            .arg(&mount)
            .arg(&writable),
        Backend::Hdiutil => attach
            .arg("attach")
            .arg(&writable)
            .args(["-readwrite", "-noautoopen", "-nobrowse", "-mountpoint"])
            .arg(&mount),
    };
    let result = run_image(&mut attach).and_then(|_| {
        let result = style(&mount);
        backend.eject(&mount)?;
        result
    });
    let _ = fs::remove_dir(&mount);
    result?;
    backend.image(&writable, package, false)
}

fn run_image(cmd: &mut Command) -> Result<()> {
    let output = cmd.output()?;
    let stdout = image_log(&output.stdout);
    let stderr = image_log(&output.stderr);
    if !stderr.is_empty() {
        eprintln!("{stderr}");
    }
    if !stdout.is_empty() {
        println!("{stdout}");
    }
    if !output.status.success() {
        return Err(format!("DMG operation failed ({})", output.status).into());
    }
    Ok(())
}

const FINDER_WIDTH: f64 = 660.0;
const FINDER_HEIGHT: f64 = 400.0;
const TEMPLATE_BOUNDS: &[u8] = b"{{400, 200}, {660, 400}}";

#[repr(C)]
struct DisplayBounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(display: u32) -> DisplayBounds;
}

fn centered_layout(mut layout: Vec<u8>, display: DisplayBounds) -> Result<Vec<u8>> {
    if !display.width.is_finite()
        || !display.height.is_finite()
        || display.width <= 0.0
        || display.height <= 0.0
    {
        return Ok(layout);
    }

    let x = (display.x + ((display.width - FINDER_WIDTH) / 2.0).max(0.0)).round() as i64;
    let y = (display.y + ((display.height - FINDER_HEIGHT) / 2.0).max(0.0)).round() as i64;
    let spaced = format!("{{{{{x}, {y}}}, {{660, 400}}}}");
    let bounds = if spaced.len() > TEMPLATE_BOUNDS.len() {
        format!("{{{{{x},{y}}},{{660,400}}}}")
    } else {
        spaced
    };
    if bounds.len() > TEMPLATE_BOUNDS.len() {
        return Err("Finder window coordinates exceed the layout template".into());
    }

    // Keep the binary plist string length and DS_Store block offsets intact.
    let mut hits = layout
        .windows(TEMPLATE_BOUNDS.len())
        .enumerate()
        .filter(|(_, value)| *value == TEMPLATE_BOUNDS);
    let (offset, _) = hits
        .next()
        .ok_or("Finder window bounds missing from layout template")?;
    if hits.next().is_some() {
        return Err("Multiple Finder window bounds in layout template".into());
    }
    let field = &mut layout[offset..offset + TEMPLATE_BOUNDS.len()];
    field.fill(b' ');
    field[..bounds.len()].copy_from_slice(bounds.as_bytes());
    Ok(layout)
}

fn style(volume: &Path) -> Result<()> {
    let app = volume.join("MeterNest.app");
    if !app.is_dir() || fs::read_link(volume.join("Applications"))? != Path::new("/Applications") {
        return Err("Incomplete MeterNest install layout".into());
    }
    let listing = volume.join(".DS_Store");
    let template = fs::read(root().join("xtask/assets/dmg-layout.dsstore"))?;
    let display = unsafe { CGDisplayBounds(CGMainDisplayID()) };
    fs::write(&listing, centered_layout(template, display)?)?;
    fs::set_permissions(&listing, fs::Permissions::from_mode(0o644))?;
    let names = Command::new("/usr/bin/xattr").arg(&app).output()?;
    if !names.status.success() {
        return Err("Could not read application attributes".into());
    }
    if String::from_utf8_lossy(&names.stdout)
        .lines()
        .any(|name| name == "com.apple.FinderInfo")
    {
        execute(
            Command::new("/usr/bin/xattr")
                .args(["-d", "com.apple.FinderInfo"])
                .arg(&app),
        )?;
    }
    execute(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(&app),
    )?;
    Ok(())
}

fn set_resource_fork(file: &Path, data: &[u8]) -> Result<()> {
    let path = CString::new(file.as_os_str().as_bytes())?;
    let name = c"com.apple.ResourceFork";
    if unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            data.as_ptr().cast(),
            data.len(),
            0,
            0,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

pub fn icon(package: &Path) -> Result<()> {
    let scratch = Scratch::create(&std::env::temp_dir())?;
    let icon = scratch.0.join("icon.icns");
    fs::copy(root().join("app/icons/icon.icns"), &icon)?;
    execute(Command::new("/usr/bin/sips").arg("-i").arg(&icon))?;
    let output = Command::new("/usr/bin/xattr")
        .args(["-px", "com.apple.ResourceFork"])
        .arg(&icon)
        .output()?;
    if !output.status.success() {
        return Err("Could not read DMG icon resource".into());
    }
    let hex: Vec<_> = output
        .stdout
        .iter()
        .copied()
        .filter(u8::is_ascii_hexdigit)
        .collect();
    if hex.is_empty() || hex.len() % 2 != 0 {
        return Err("Invalid DMG icon resource".into());
    }
    let data = hex
        .chunks_exact(2)
        .map(|part| u8::from_str_radix(std::str::from_utf8(part).unwrap(), 16))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    set_resource_fork(package, &data)?;
    execute(
        Command::new("/usr/bin/SetFile")
            .args([OsStr::new("-a"), OsStr::new("C")])
            .arg(package),
    )?;
    let flags = Command::new("/usr/bin/GetFileInfo")
        .arg("-a")
        .arg(package)
        .output()?;
    if !flags.status.success() || !flags.stdout.contains(&b'C') {
        return Err("DMG icon flag is missing".into());
    }
    Ok(())
}

fn copy_resources(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let destination = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_resources(&entry.path(), &destination)?;
        } else {
            fs::copy(entry.path(), destination)?;
        }
    }
    Ok(())
}

pub fn signing_identity() -> Result<String> {
    let id = match std::env::var("METERNEST_SIGN_IDENTITY") {
        Ok(value) if value == "-" => return Ok(value),
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => fs::read_to_string(root().join(".env.signing"))
            .map_err(|_| "请配置 .env.signing 或 METERNEST_SIGN_IDENTITY 指定签名证书指纹")?,
        Err(err) => return Err(err.into()),
    };
    let id = id.trim().to_ascii_uppercase();
    if id.len() != 40 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("签名证书指纹必须为 40 位十六进制".into());
    }
    let list = Command::new("/usr/bin/security")
        .args(["find-identity", "-p", "codesigning"])
        .output()?;
    if !list.status.success()
        || !String::from_utf8_lossy(&list.stdout)
            .lines()
            .any(|line| line.split_whitespace().nth(1) == Some(id.as_str()))
    {
        return Err("钥匙串中未找到指定的代码签名身份，请检查证书和私钥".into());
    }
    Ok(id)
}

pub fn build(
    target: &Path,
    release: &Path,
    version: &str,
    arch: super::MacArch,
    identity: &str,
    vault: Option<&super::keychain::Helper>,
) -> Result<()> {
    let scratch = Scratch::create(target)?;
    let volume = scratch.0.join("volume");
    let app = volume.join("MeterNest.app");
    let contents = app.join("Contents");
    let resources = contents.join("Resources");
    let macos = contents.join("MacOS");
    fs::create_dir_all(&macos)?;
    fs::create_dir_all(resources.join("bin"))?;
    let info = include_str!("../assets/Info.plist").replace("@VERSION@", version);
    fs::write(contents.join("Info.plist"), info)?;
    fs::copy(target.join("meternest"), macos.join("MeterNest"))?;
    fs::copy(
        root().join("app/icons/icon.icns"),
        resources.join("icon.icns"),
    )?;
    if let Some(vault) = vault {
        vault.install(&macos)?;
    }
    let helper = resources.join("bin/meternest-wake-helper");
    fs::copy(target.join("meternest-wake-helper"), &helper)?;
    let expected = match arch {
        super::MacArch::Apple => "arm64",
        super::MacArch::Intel => "x86_64",
    };
    for binary in [macos.join("MeterNest"), helper.clone()] {
        let result = Command::new("/usr/bin/lipo")
            .arg("-archs")
            .arg(&binary)
            .output()?;
        if !result.status.success() || String::from_utf8_lossy(&result.stdout).trim() != expected {
            return Err(format!("Expected {expected} binary at {}", binary.display()).into());
        }
    }
    copy_resources(&root().join("app/resources"), &resources)?;
    for (path, identifier) in [
        (&helper, "com.meternest.desktop.wake-helper"),
        (&app, "com.meternest.desktop"),
    ] {
        let mut sign = Command::new("/usr/bin/codesign");
        if path == &app && vault.is_some() {
            sign.args(["--options", "runtime"]);
        }
        execute(
            sign.args([
                "--force",
                "--sign",
                identity,
                "--identifier",
                identifier,
                "--timestamp=none",
            ])
            .arg(path),
        )?;
        if identity != "-" {
            let requirement =
                format!(r#"=identifier "{identifier}" and certificate leaf = H"{identity}""#);
            execute(
                Command::new("/usr/bin/codesign")
                    .args(["--verify", "--strict", "-R", &requirement])
                    .arg(path),
            )?;
        }
    }
    std::os::unix::fs::symlink("/Applications", volume.join("Applications"))?;
    let name = arch.dmg_name(version);
    let package = scratch.0.join(&name);
    create_image(&volume, &package)?;
    let destination = release.join(name);
    fs::copy(&package, &destination)?;
    icon(&destination)?;
    println!("{}", destination.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn image_logs_keep_progress_and_warnings_on_separate_lines() {
        assert_eq!(
            super::image_log(b"\n/tmp/a b.dmg created"),
            "created: /tmp/a b.dmg"
        );
        assert_eq!(super::image_log(b"created: old.dmg"), "created: old.dmg");
        assert_eq!(
            super::image_log(b"\r[99%] \r[100%]\r\nWARNING: test"),
            "[99%]\n[100%]\nWARNING: test"
        );
    }

    #[test]
    fn image_backend_requires_folder_options_and_zlib() {
        assert!(super::supports_folder_image(
            "--volumeName --format RAW UDZO"
        ));
        for help in [
            "",
            "unknown verb image",
            "--format UDZO",
            "--volumeName --format RAW",
        ] {
            assert!(!super::supports_folder_image(help));
        }
    }

    use super::*;

    #[test]
    fn centers_finder_bounds_without_changing_layout_offsets() {
        let template = include_bytes!("../assets/dmg-layout.dsstore");
        let result = centered_layout(
            template.to_vec(),
            DisplayBounds {
                x: 0.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
            },
        )
        .unwrap();
        let expected = b"{{630, 340}, {660, 400}}";
        assert_eq!(result.len(), template.len());
        assert_eq!(
            result
                .windows(expected.len())
                .position(|part| part == expected),
            template
                .windows(TEMPLATE_BOUNDS.len())
                .position(|part| part == TEMPLATE_BOUNDS)
        );

        let wide = centered_layout(
            template.to_vec(),
            DisplayBounds {
                x: 0.0,
                y: 0.0,
                width: 3840.0,
                height: 2160.0,
            },
        )
        .unwrap();
        let expected = b"{{1590,880},{660,400}}";
        assert!(wide.windows(expected.len()).any(|part| part == expected));
    }
}
