use crate::automations::codex_client::read_owned;
use crate::error::AppError;
use crate::util::sha256_hex;
use std::ffi::c_void;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::ptr;

const CODEX_SERVICE: &str = "Codex Auth";
pub(crate) const VAULT_SERVICE: &str = "MeterNest Codex Accounts";
const NOT_FOUND: i32 = -25300;

type Item = *mut c_void;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecKeychainFindGenericPassword(
        keychains: Item,
        service_len: u32,
        service: *const u8,
        account_len: u32,
        account: *const u8,
        length: *mut u32,
        data: *mut Item,
        item: *mut Item,
    ) -> i32;
    fn SecKeychainItemFreeContent(attributes: Item, data: Item) -> i32;
    fn SecKeychainAddGenericPassword(
        keychain: Item,
        service_len: u32,
        service: *const u8,
        account_len: u32,
        account: *const u8,
        length: u32,
        data: *const u8,
        item: *mut Item,
    ) -> i32;
    fn SecKeychainItemModifyAttributesAndData(
        item: Item,
        attributes: Item,
        length: u32,
        data: *const u8,
    ) -> i32;
    fn SecKeychainItemDelete(item: Item) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(item: Item);
}

struct KeychainItem(Item);

impl Drop for KeychainItem {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

fn keychain_error() -> AppError {
    AppError::message("无法访问登录凭据，请检查 macOS 钥匙串权限。")
}

fn find_item(
    service: &str,
    account: &str,
    read: bool,
) -> Result<Option<(KeychainItem, String)>, AppError> {
    let mut item = ptr::null_mut();
    let mut data = ptr::null_mut();
    let mut length = 0;
    let code = unsafe {
        SecKeychainFindGenericPassword(
            ptr::null_mut(),
            service.len() as u32,
            service.as_ptr(),
            account.len() as u32,
            account.as_ptr(),
            if read { &mut length } else { ptr::null_mut() },
            if read { &mut data } else { ptr::null_mut() },
            &mut item,
        )
    };
    if code == NOT_FOUND {
        return Ok(None);
    }
    if code != 0 || item.is_null() {
        return Err(keychain_error());
    }
    let item = KeychainItem(item);
    if !read {
        return Ok(Some((item, String::new())));
    }
    let value = if !data.is_null() && length <= 1024 * 1024 {
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length as usize) };
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| keychain_error())
    } else {
        Err(keychain_error())
    };
    if !data.is_null() {
        unsafe { SecKeychainItemFreeContent(ptr::null_mut(), data) };
    }
    value.map(|raw| Some((item, raw)))
}

pub(crate) fn keychain_read(service: &str, account: &str) -> Result<Option<String>, AppError> {
    Ok(find_item(service, account, true)?.map(|(_, raw)| raw))
}

pub(crate) fn add_master(value: &str) -> Result<(), AppError> {
    let service = crate::vault::MASTER;
    let account = crate::vault::KEY_ID;
    let code = unsafe {
        SecKeychainAddGenericPassword(
            ptr::null_mut(), service.len() as u32, service.as_ptr(),
            account.len() as u32, account.as_ptr(), value.len() as u32,
            value.as_ptr(), ptr::null_mut(),
        )
    };
    (code == 0).then_some(()).ok_or_else(keychain_error)
}

pub(crate) fn keychain_write(service: &str, account: &str, value: &str) -> Result<(), AppError> {
    let code = if let Some((item, _)) = find_item(service, account, false)? {
        unsafe {
            SecKeychainItemModifyAttributesAndData(
                item.0,
                ptr::null_mut(),
                value.len() as u32,
                value.as_ptr(),
            )
        }
    } else {
        unsafe {
            SecKeychainAddGenericPassword(
                ptr::null_mut(),
                service.len() as u32,
                service.as_ptr(),
                account.len() as u32,
                account.as_ptr(),
                value.len() as u32,
                value.as_ptr(),
                ptr::null_mut(),
            )
        }
    };
    (code == 0).then_some(()).ok_or_else(keychain_error)
}

pub fn saved_exists(id: &str) -> Result<bool, AppError> {
    Ok(saved_read(id)?.is_some())
}

pub fn saved_read(id: &str) -> Result<Option<String>, AppError> {
    crate::vault::read(VAULT_SERVICE, id)
}

pub fn saved_write(id: &str, raw: &str) -> Result<(), AppError> {
    crate::vault::write(VAULT_SERVICE, id, raw)
}

pub fn saved_remove(id: &str) -> Result<(), AppError> {
    crate::vault::remove(VAULT_SERVICE, id)
}

pub(crate) fn keychain_remove(service: &str, id: &str) -> Result<(), AppError> {
    if let Some((item, _)) = find_item(service, id, false)? {
        let code = unsafe { SecKeychainItemDelete(item.0) };
        if code != 0 && code != NOT_FOUND {
            return Err(keychain_error());
        }
    }
    Ok(())
}

#[derive(Clone, PartialEq, Eq)]
pub enum NativeStore {
    File(PathBuf),
    Keychain(String),
}

impl NativeStore {
    pub fn open(home: &Path) -> Result<Self, AppError> {
        let config = home.join("config.toml");
        let mode = match std::fs::symlink_metadata(&config) {
            Ok(_) => {
                let body = read_owned(&config)?;
                static STORE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                    regex::Regex::new(
                        r#"(?m)^\s*cli_auth_credentials_store\s*=\s*["']([^"']+)["']"#,
                    )
                    .unwrap()
                });
                let top = body
                    .lines()
                    .take_while(|line| !line.trim_start().starts_with('['))
                    .collect::<Vec<_>>()
                    .join("\n");
                STORE
                    .captures(&top)
                    .map(|capture| capture[1].to_owned())
                    .unwrap_or_else(|| "file".into())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => "file".into(),
            Err(error) => return Err(error.into()),
        };
        let path = home.join("auth.json");
        match mode.as_str() {
            "file" => Ok(Self::File(path)),
            "keyring" | "auto" => {
                let canonical = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
                let account = format!(
                    "cli|{}",
                    &sha256_hex(canonical.to_string_lossy().as_bytes())[..16]
                );
                if mode == "keyring" || find_item(CODEX_SERVICE, &account, false)?.is_some() {
                    Ok(Self::Keychain(account))
                } else if path.is_file() {
                    Ok(Self::File(path))
                } else {
                    Ok(Self::Keychain(account))
                }
            }
            _ => Err(AppError::message("当前 Codex 登录存储模式不支持账号管理。")),
        }
    }

    pub fn read(&self) -> Result<Option<String>, AppError> {
        match self {
            Self::File(path) => match std::fs::symlink_metadata(path) {
                Ok(_) => read_owned(path).map(Some),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error.into()),
            },
            Self::Keychain(account) => keychain_read(CODEX_SERVICE, account),
        }
    }

    pub fn replace(&self, previous: Option<&str>, next: &str) -> Result<(), AppError> {
        if self.read()?.as_deref() != previous {
            return Err(AppError::message(
                "本机 Codex 登录已变化，请重新检测后再切换。",
            ));
        }
        match self {
            Self::File(path) => write_private(path, next),
            Self::Keychain(account) => {
                // Codex's Keychain entries are compact JSON. The existing quota
                // reader uses security -w, which prints multiline data as hex.
                let value: serde_json::Value = serde_json::from_str(next)
                    .map_err(|_| AppError::message("Codex 登录凭据格式无效。"))?;
                keychain_write(CODEX_SERVICE, account, &value.to_string())
            }
        }
    }
}

pub fn write_private(path: &Path, raw: &str) -> Result<(), AppError> {
    let parent = path
        .parent()
        .ok_or_else(|| AppError::message("无法定位 Codex 登录目录。"))?;
    let metadata = std::fs::metadata(parent)?;
    if !metadata.is_dir()
        || metadata.uid() != unsafe { libc::getuid() }
        || metadata.mode() & 0o022 != 0
    {
        return Err(AppError::message("Codex 登录目录的所有者或权限不安全。"));
    }
    let temporary = parent.join(format!(".meternest-auth-{:016x}", rand::random::<u64>()));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temporary)?;
    let written = file
        .write_all(raw.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::rename(&temporary, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written.map_err(Into::into)
}
