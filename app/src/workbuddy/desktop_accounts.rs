use crate::automations::codex_client::read_owned;
use crate::codex_accounts::storage::{keychain_read, keychain_write, write_private};
use crate::error::AppError;
use serde_json::Value;
use std::path::PathBuf;

const SERVICE: &str = "MeterNest WorkBuddy Desktop Accounts";

fn path() -> Result<PathBuf, AppError> {
    super::standalone::shared_dir()
        .map(|dir| dir.join("auth/workbuddy-desktop.info"))
        .ok_or_else(|| super::failure("AUTH_REQUIRED"))
}

fn id_of(raw: &str) -> Option<String> {
    let value: Value = serde_json::from_str(raw).ok()?;
    let account = &value["account"];
    let uid = account["uid"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| account["uid"].as_u64().map(|uid| uid.to_string()))?;
    if uid.is_empty() || value["auth"]["accessToken"].is_null() {
        return None;
    }
    Some(super::browser::account_id(
        &uid,
        account["enterpriseId"].as_str().unwrap_or(""),
    ))
}

fn current() -> Result<(PathBuf, String, String), AppError> {
    let path = path()?;
    super::standalone::identity_stamp().ok_or_else(|| super::failure("AUTH_REQUIRED"))?;
    let raw = read_owned(&path)?;
    let id = id_of(&raw).ok_or_else(|| super::failure("AUTH_REQUIRED"))?;
    Ok((path, raw, id))
}

pub(crate) fn active() -> Option<String> {
    current().ok().map(|(_, _, id)| id)
}

pub(super) fn archive(id: &str) -> Result<(), AppError> {
    let (_, raw, active) = current()?;
    if active != id {
        return Err(super::failure("SESSION_CHANGED"));
    }
    keychain_write(SERVICE, id, &raw)
}

pub(super) fn forget(id: &str) -> Result<(), AppError> {
    crate::codex_accounts::storage::keychain_remove(SERVICE, id)
}

fn require_closed() -> Result<(), AppError> {
    use objc2_app_kit::NSWorkspace;
    let applications = NSWorkspace::sharedWorkspace().runningApplications();
    if applications.iter().any(|app| {
        app.bundleURL()
            .and_then(|url| url.lastPathComponent())
            .is_some_and(|name| name.to_string().eq_ignore_ascii_case("WorkBuddy.app"))
    }) {
        return Err(AppError::message(
            "请先保存任务并退出 WorkBuddy，再切换客户端账号。",
        ));
    }
    Ok(())
}

pub(super) async fn switch(app: crate::desktop::AppHandle, id: &str) -> Result<(), AppError> {
    require_closed()?;
    let (path, original, previous_id) = current()?;
    if previous_id == id {
        return Ok(());
    }
    let target = keychain_read(SERVICE, id)?.ok_or_else(|| super::failure("AUTH_REQUIRED"))?;
    if id_of(&target).as_deref() != Some(id) {
        return Err(super::failure("AUTH_REQUIRED"));
    }
    keychain_write(SERVICE, &previous_id, &original)?;
    require_closed()?;
    if current()?.1 != original {
        return Err(super::failure("SESSION_CHANGED"));
    }
    write_private(&path, &target)?;
    let mut client = super::standalone::StandaloneClient::new(app);
    let summary = client.credits(false).await.map(|_| ());
    let result = validate_switch(summary, async { client.identity().await.map(|_| ()) }).await;
    let (_, actual, actual_id) = current()?;
    if actual != target || actual_id != id {
        return Err(super::failure("SESSION_CHANGED"));
    }
    if let Err(error) = result {
        write_private(&path, &original)?;
        return Err(error);
    }
    Ok(())
}

// New desktop versions can still validate local identity and expiry even when
// their points runtime is incompatible. Never ignore a rejected login.
async fn validate_switch(
    summary: Result<(), AppError>,
    identity: impl std::future::Future<Output = Result<(), AppError>>,
) -> Result<(), AppError> {
    match summary {
        Err(error) if error.code == "UNSUPPORTED_RUNTIME" => identity.await,
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incompatible_points_runtime_requires_valid_identity() {
        futures::executor::block_on(async {
            let unsupported = || Err(super::super::failure("UNSUPPORTED_RUNTIME"));
            assert!(validate_switch(unsupported(), async { Ok(()) })
                .await
                .is_ok());
            for code in ["AUTH_EXPIRED", "AUTH_REQUIRED", "SESSION_CHANGED"] {
                let result =
                    validate_switch(unsupported(), async { Err(super::super::failure(code)) })
                        .await;
                assert_eq!(result.unwrap_err().code, code);
                let result =
                    validate_switch(Err(super::super::failure(code)), async { Ok(()) }).await;
                assert_eq!(result.unwrap_err().code, code);
            }
        });
    }
}
