use core_foundation::base::TCFType;
use core_foundation::date::{kCFAbsoluteTimeIntervalSince1970, CFDate, CFDateRef};
use core_foundation::string::{CFString, CFStringRef};
use serde::{Deserialize, Serialize};
use std::ffi::{CStr, CString};
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read};
use std::mem::{size_of, MaybeUninit};
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

const MAX_PLAN_SIZE: u64 = 4096;
const MAX_LEAD_MS: f64 = 8.0 * 86_400_000.0;

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPMSchedulePowerEvent(date: CFDateRef, owner: CFStringRef, kind: CFStringRef) -> i32;
    fn IOPMCancelScheduledPowerEvent(date: CFDateRef, owner: CFStringRef, kind: CFStringRef)
        -> i32;
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Plan {
    enabled: bool,
    pid: i32,
    wake_at: f64,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct Status {
    wake_at: f64,
    requested_wake_at: f64,
    outcome: String,
    at: f64,
}

fn read_owned_json<T: serde::de::DeserializeOwned>(path: &Path, owner: u32) -> Option<T> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.uid() != owner
        || meta.mode() & 0o022 != 0
        || !(2..=MAX_PLAN_SIZE).contains(&meta.len())
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_PLAN_SIZE + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_PLAN_SIZE)
        .then(|| serde_json::from_slice(&bytes).ok())
        .flatten()
}

fn app_running(pid: i32, owner: u32) -> bool {
    if pid <= 0 {
        return false;
    }
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let mut path = [0_i8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    unsafe {
        let size = size_of::<libc::proc_bsdinfo>() as i32;
        if libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        ) != size
            || info.assume_init().pbi_uid != owner
        {
            return false;
        }
        let len = libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32);
        len > 0
            && CStr::from_ptr(path.as_ptr())
                .to_bytes()
                .ends_with(b"/MeterNest.app/Contents/MacOS/MeterNest")
    }
}

fn wake_target(plan: &Plan, now: f64, app_present: bool) -> f64 {
    if plan.enabled
        && app_present
        && plan.wake_at.is_finite()
        && plan.wake_at > now + 1000.0
        && plan.wake_at <= now + MAX_LEAD_MS
    {
        plan.wake_at
    } else {
        0.0
    }
}

fn stable(previous: &Status, target: f64) -> bool {
    previous.wake_at == target
        && previous.outcome
            == if target > 0.0 {
                "scheduled"
            } else {
                "cancelled"
            }
}

fn cf_date(unix_millis: f64) -> CFDate {
    CFDate::new(unix_millis / 1000.0 - unsafe { kCFAbsoluteTimeIntervalSince1970 })
}

fn write_status(path: &Path, status: &Status) -> io::Result<()> {
    let mut template = CString::new(path.with_extension("json.XXXXXX").as_os_str().as_bytes())
        .map_err(io::Error::other)?
        .into_bytes_with_nul();
    let fd = unsafe { libc::mkstemp(template.as_mut_ptr().cast()) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let temporary = Path::new(std::ffi::OsStr::from_bytes(&template[..template.len() - 1]));
    let file = unsafe { File::from_raw_fd(fd) };
    let result = (|| {
        serde_json::to_writer(&file, status)?;
        file.set_permissions(Permissions::from_mode(0o644))?;
        file.sync_all()?;
        fs::rename(temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

pub fn run() -> u8 {
    let args: Vec<_> = std::env::args_os().collect();
    if unsafe { libc::geteuid() } != 0 || args.len() != 3 {
        return 77;
    }
    let Some(uid) = args[1]
        .to_str()
        .and_then(|arg| arg.parse::<i32>().ok())
        .filter(|uid| *uid >= 501)
        .map(|uid| uid as u32)
    else {
        return 64;
    };
    let home = PathBuf::from(&args[2]);
    if !home.starts_with("/Users")
        || home == Path::new("/Users")
        || !fs::symlink_metadata(&home).is_ok_and(|meta| meta.is_dir() && meta.uid() == uid)
    {
        return 64;
    }
    let owner = CFString::new(&format!("com.meternest.desktop.wake.{uid}"));
    let event = CFString::new("wake");
    let status_path = PathBuf::from(format!("/var/db/com.meternest.wake.{uid}.json"));
    let plan: Plan = read_owned_json(
        &home.join("Library/Application Support/MeterNest/wake-plan.json"),
        uid,
    )
    .unwrap_or_default();
    let previous: Status = read_owned_json(&status_path, 0).unwrap_or_default();
    let now = (CFDate::now().abs_time() + unsafe { kCFAbsoluteTimeIntervalSince1970 }) * 1000.0;
    let target = wake_target(&plan, now, plan.enabled && app_running(plan.pid, uid));
    if stable(&previous, target) {
        return 0;
    }
    let code = unsafe {
        if previous.wake_at > 0.0 {
            IOPMCancelScheduledPowerEvent(
                cf_date(previous.wake_at).as_concrete_TypeRef(),
                owner.as_concrete_TypeRef(),
                event.as_concrete_TypeRef(),
            );
        }
        if target > 0.0 {
            IOPMSchedulePowerEvent(
                cf_date(target).as_concrete_TypeRef(),
                owner.as_concrete_TypeRef(),
                event.as_concrete_TypeRef(),
            )
        } else {
            0
        }
    };
    let outcome = if code != 0 {
        "error"
    } else if target > 0.0 {
        "scheduled"
    } else {
        "cancelled"
    };
    let status = Status {
        wake_at: if code == 0 { target } else { 0.0 },
        requested_wake_at: target,
        outcome: outcome.to_owned(),
        at: now,
    };
    if write_status(&status_path, &status).is_err() {
        return 74;
    }
    u8::from(code != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_wake_target_to_enabled_running_app_and_allowed_window() {
        let now = 10_000.0;
        let mut plan = Plan {
            enabled: true,
            pid: 42,
            wake_at: now + 30_000.0,
        };
        assert_eq!(wake_target(&plan, now, true), 40_000.0);
        assert_eq!(wake_target(&plan, now, false), 0.0);
        plan.wake_at = now + 1000.0;
        assert_eq!(wake_target(&plan, now, true), 0.0);
        plan.wake_at = now + MAX_LEAD_MS + 1.0;
        assert_eq!(wake_target(&plan, now, true), 0.0);
    }

    #[test]
    fn scheduled_target_is_idempotent_and_failure_can_retry() {
        let mut status = Status {
            wake_at: 42.0,
            outcome: "scheduled".into(),
            ..Status::default()
        };
        assert!(stable(&status, 42.0));
        status.outcome = "error".into();
        assert!(!stable(&status, 42.0));
    }
}
