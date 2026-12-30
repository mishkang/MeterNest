// A private socket pair provides a kernel-issued peer audit token to the helper.
// Never send the master key via command-line arguments, files, or stdout.
use crate::{error::AppError, util::sha256_hex};
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use zeroize::Zeroizing;

pub fn read(existing: bool, digest: &str) -> Result<Zeroizing<String>, AppError> {
    let path = std::env::current_exe()?
        .parent()
        .ok_or_else(failed)?
        .join("meternest-keychain-helper");
    if sha256_hex(&std::fs::read(&path)?) != digest {
        return Err(failed());
    }
    let (mut client, server) = UnixStream::pair()?;
    let mut child = Command::new(path)
        .env_clear()
        .stdin(Stdio::from(OwnedFd::from(server)))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut raw = Zeroizing::new(String::with_capacity(44));
    let result = client
        .write_all(if existing { b"R" } else { b"C" })
        .and_then(|_| client.take(45).read_to_string(&mut raw));
    let status = child.wait()?;
    if status.code() == Some(4) {
        return Err(AppError::message(
            "无法解密账号数据，请检查钥匙串和 accounts.enc。原文件已保留。",
        ));
    }
    if !status.success() || result.ok() != Some(44) {
        return Err(failed());
    }
    Ok(raw)
}

fn failed() -> AppError {
    AppError::message("无法访问登录凭据，请检查 macOS 钥匙串权限。")
}
