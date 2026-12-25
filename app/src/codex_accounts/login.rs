use super::storage::write_private;
use crate::error::AppError;
use crate::monitor::local_client::{codex_command, write_message};
use serde_json::{json, Value};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Child;
use tokio::sync::watch;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(15 * 60);

pub struct Profile(pub PathBuf);

impl Profile {
    pub fn create() -> Result<Self, AppError> {
        let path = std::env::temp_dir().join(format!("meternest-codex-{:032x}", rand::random::<u128>()));
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        let profile = Self(path);
        write_private(&profile.0.join("config.toml"), "cli_auth_credentials_store = \"file\"\n")?;
        Ok(profile)
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn login_error() -> AppError {
    AppError::message("Codex 登录未完成，请重试。")
}

fn timeout_error(browser_opened: bool) -> AppError {
    if browser_opened {
        AppError::new("CODEX_LOGIN_TIMEOUT", "Codex 登录已超时。请关闭旧授权页，在 MeterNest 中重新发起登录。")
    } else {
        login_error()
    }
}

fn browser_url(value: &Value) -> Option<url::Url> {
    let url = url::Url::parse(value.as_str()?).ok()?;
    (url.scheme() == "https" && matches!(url.host_str(), Some("auth.openai.com" | "chatgpt.com"))
        && url.username().is_empty() && url.password().is_none() && url.port().is_none())
        .then_some(url)
}

/// Codex owns the browser authorization and callback in this isolated profile.
pub async fn sign_in(profile: &Path, proxy: &str, (mut cancel, handle): super::BrowserLogin) -> Result<(), AppError> {
    let mut child = codex_command(proxy)?
        .env("CODEX_HOME", profile)
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY")
        .arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| login_error())?;
    let result = wait_for_login(&mut cancel, login_session(&mut child, handle)).await;
    drop(cancel);
    // Stop the callback server before the temporary profile is removed.
    let _ = child.kill().await;
    result
}

async fn wait_for_login(
    cancel: &mut watch::Receiver<bool>,
    login: impl std::future::Future<Output = Result<(), AppError>>,
) -> Result<(), AppError> {
    tokio::select! {
        biased;
        _ = cancel.wait_for(|value| *value) => Err(AppError::new("CODEX_LOGIN_CANCELLED", "已取消 Codex 登录。")),
        result = login => result,
    }
}

async fn login_session(child: &mut Child, handle: crate::core::CoreHandle) -> Result<(), AppError> {
    let mut stdin = child.stdin.take().ok_or_else(login_error)?;
    let stdout = child.stdout.take().ok_or_else(login_error)?;
    let mut lines = BufReader::new(stdout.take(2 * 1024 * 1024)).lines();
    write_message(&mut stdin, &json!({
        "id": 1, "method": "initialize", "params": {
            "clientInfo": {"name":"meternest","title":"MeterNest","version":env!("CARGO_PKG_VERSION")}
        }
    })).await.map_err(|_| login_error())?;
    let mut login_id = None;
    let mut initialized = false;
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    while let Some(line) = tokio::time::timeout_at(deadline, lines.next_line())
        .await.map_err(|_| timeout_error(login_id.is_some()))?.map_err(|_| login_error())? {
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        match message["id"].as_i64() {
            Some(1) if !initialized => {
                if message.get("result").is_none() {
                    return Err(login_error());
                }
                write_message(&mut stdin, &json!({"method":"initialized"})).await.map_err(|_| login_error())?;
                write_message(&mut stdin, &json!({
                    "id":2,"method":"account/login/start","params":{"type":"chatgpt"}
                })).await.map_err(|_| login_error())?;
                initialized = true;
                deadline = tokio::time::Instant::now() + Duration::from_secs(30);
            }
            Some(2) if login_id.is_none() => {
                let result = &message["result"];
                let id = result["loginId"].as_str().ok_or_else(login_error)?;
                let url = browser_url(&result["authUrl"]).ok_or_else(login_error)?;
                if !crate::macos::open_url(url.as_str()) {
                    return Err(login_error());
                }
                handle.post_job(Box::new(move |core| {
                    if core.codex_login_cancel.as_ref().is_some_and(|tx| !*tx.borrow()) {
                        core.codex_login_url = Some(url.to_string());
                        for window in crate::windows::settings_windows(core) {
                            let _ = window.emit("codex-login-ready", ());
                        }
                    }
                }));
                deadline = tokio::time::Instant::now() + LOGIN_TIMEOUT;
                login_id = Some(id.to_owned());
            }
            None if login_id.is_some() && message["method"] == "account/login/completed"
                && message["params"]["loginId"].as_str() == login_id.as_deref() =>
            {
                return if message["params"]["success"] == true { Ok(()) } else { Err(login_error()) };
            }
            _ => {}
        }
    }
    Err(login_error())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_timeout_is_distinct_from_startup_failure() {
        assert!(LOGIN_TIMEOUT > Duration::from_secs(300));
        assert_eq!(timeout_error(true).code, "CODEX_LOGIN_TIMEOUT");
        assert_ne!(timeout_error(false).code, "CODEX_LOGIN_TIMEOUT");
    }

    #[tokio::test]
    async fn requested_cancellation_wins_before_login_can_be_saved() {
        let (send, mut cancel) = watch::channel(false);
        send.send(true).unwrap();
        let result = wait_for_login(&mut cancel, async { Ok(()) }).await;
        assert_eq!(result.unwrap_err().code, "CODEX_LOGIN_CANCELLED");
    }

    #[tokio::test]
    async fn a_completed_login_is_returned_when_not_cancelled() {
        let (_send, mut cancel) = watch::channel(false);
        assert!(wait_for_login(&mut cancel, async { Ok(()) }).await.is_ok());
    }
}
