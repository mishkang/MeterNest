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

struct Mount(Option<PathBuf>);
impl Mount {
    fn detach(&mut self) -> Result<()> {
        if let Some(path) = &self.0 {
            execute(Command::new("/usr/bin/hdiutil").arg("detach").arg(path))?;
            self.0 = None;
        }
        Ok(())
    }
}
impl Drop for Mount {
    fn drop(&mut self) {
        let _ = self.detach();
    }
}

fn convert(source: &Path, target: &Path, format: &str) -> Result<()> {
    execute(
        Command::new("/usr/bin/hdiutil")
            .arg("convert")
            .arg(source)
            .args(["-format", format, "-o"])
            .arg(target),
    )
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
    if !display.width.is_finite() || !display.height.is_finite()
        || display.width <= 0.0 || display.height <= 0.0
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
    let mut hits = layout.windows(TEMPLATE_BOUNDS.len())
        .enumerate()
        .filter(|(_, value)| *value == TEMPLATE_BOUNDS);
    let (offset, _) = hits.next().ok_or("Finder window bounds missing from layout template")?;
    if hits.next().is_some() {
        return Err("Multiple Finder window bounds in layout template".into());
    }
    let field = &mut layout[offset..offset + TEMPLATE_BOUNDS.len()];
    field.fill(b' ');
    field[..bounds.len()].copy_from_slice(bounds.as_bytes());
    Ok(layout)
}

pub fn style(package: &Path) -> Result<()> {
    let scratch = Scratch::create(package.parent().ok_or("Invalid DMG path")?)?;
    let writable = scratch.0.join("writable.dmg");
    let compressed = scratch.0.join("compressed.dmg");
    convert(package, &writable, "UDRW")?;
    let mount = scratch.0.join("mount");
    fs::create_dir(&mount)?;
    execute(
        Command::new("/usr/bin/hdiutil")
            .arg("attach")
            .arg(&writable)
            .args([
                "-readwrite",
                "-noverify",
                "-noautoopen",
                "-nobrowse",
                "-mountpoint",
            ])
            .arg(&mount),
    )?;
    let mut mounted = Mount(Some(mount.clone()));
    let app = mount.join("MeterNest.app");
    if !app.is_dir() || fs::read_link(mount.join("Applications"))? != Path::new("/Applications") {
        return Err("Incomplete MeterNest install layout".into());
    }
    let listing = mount.join(".DS_Store");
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
    mounted.detach()?;
    convert(&writable, &compressed, "UDZO")?;
    fs::rename(compressed, package)?;
    icon(package)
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

pub fn build(target: &Path, release: &Path, version: &str, arch: super::MacArch) -> Result<()> {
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
    let helper = resources.join("bin/meternest-wake-helper");
    fs::copy(target.join("meternest-wake-helper"), &helper)?;
    let expected = match arch {
        super::MacArch::Apple => "arm64",
        super::MacArch::Intel => "x86_64",
    };
    for binary in [macos.join("MeterNest"), helper.clone()] {
        let result = Command::new("/usr/bin/lipo").arg("-archs").arg(&binary).output()?;
        if !result.status.success() || String::from_utf8_lossy(&result.stdout).trim() != expected {
            return Err(format!("Expected {expected} binary at {}", binary.display()).into());
        }
    }
    copy_resources(&root().join("app/resources"), &resources)?;
    for path in [&helper, &app] {
        execute(
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-", "--timestamp=none"])
                .arg(path),
        )?;
    }
    std::os::unix::fs::symlink("/Applications", volume.join("Applications"))?;
    let name = arch.dmg_name(version);
    let package = scratch.0.join(&name);
    execute(
        Command::new("/usr/bin/hdiutil")
            .args([
                "create",
                "-volname",
                "MeterNest",
                "-format",
                "UDZO",
                "-fs",
                "HFS+",
                "-srcfolder",
            ])
            .arg(volume)
            .arg(&package),
    )?;
    style(&package)?;
    let destination = release.join(name);
    fs::copy(&package, &destination)?;
    icon(&destination)?;
    println!("{}", destination.display());
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_finder_bounds_without_changing_layout_offsets() {
        let template = include_bytes!("../assets/dmg-layout.dsstore");
        let result = centered_layout(
            template.to_vec(),
            DisplayBounds { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 },
        ).unwrap();
        let expected = b"{{630, 340}, {660, 400}}";
        assert_eq!(result.len(), template.len());
        assert_eq!(result.windows(expected.len()).position(|part| part == expected),
            template.windows(TEMPLATE_BOUNDS.len()).position(|part| part == TEMPLATE_BOUNDS));

        let wide = centered_layout(
            template.to_vec(),
            DisplayBounds { x: 0.0, y: 0.0, width: 3840.0, height: 2160.0 },
        ).unwrap();
        let expected = b"{{1590,880},{660,400}}";
        assert!(wide.windows(expected.len()).any(|part| part == expected));
    }
}
