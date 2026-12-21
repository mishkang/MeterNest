use crate::automations::codex_client::read_owned;
use crate::codex_accounts::storage::write_private;
use crate::error::AppError;
use serde_json::Value;
use std::path::PathBuf;

pub(crate) const SERVICE: &str = "MeterNest WorkBuddy Desktop Accounts";

fn path() -> Result<PathBuf, AppError> {
    super::standalone::auth_path().ok_or_else(|| super::failure("AUTH_REQUIRED"))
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

fn uid(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|n| n.to_string()))
}

pub(super) struct Nickname {
    pub name: String,
    pub saved_at: i64,
    pub enterprise: bool,
}

fn snapshot_name(primary: &Value, expected: &str, now: i64) -> Option<Nickname> {
    let saved_at = primary["savedAt"].as_i64()?;
    // Match WorkBuddy's 30-day lifetime for the first-screen snapshot.
    if saved_at > now || saved_at < now - 30 * 86_400_000 {
        return None;
    }
    let user = uid(&primary["uid"])?;
    let workspace = match &primary["enterpriseId"] {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => uid(other)?,
    };
    if workspace.is_empty() && primary["type"].as_str().is_some_and(|t| !t.is_empty() && t != "personal") {
        return None;
    }
    if super::browser::account_id(&user, &workspace) != expected {
        return None;
    }
    let name = primary["nickname"].as_str()?.trim();
    if name.is_empty() || name.chars().count() > 200 || name.chars().any(char::is_control) {
        return None;
    }
    Some(Nickname { name: name.to_owned(), saved_at, enterprise: !workspace.is_empty() })
}

pub(super) fn cached_name(expected: &str) -> Option<Nickname> {
    let raw = read_owned(&super::ipc_client::snapshot_path()).ok()?;
    let snapshot: Value = serde_json::from_str(&raw).ok()?;
    snapshot_name(&snapshot["primary"], expected, crate::util::now_ms())
}

fn mismatch(raw: &str, snapshot: &Value) -> bool {
    let Ok(login) = serde_json::from_str::<Value>(raw) else {
        return true;
    };
    match (
        uid(&login["account"]["uid"]),
        uid(&snapshot["primary"]["uid"]),
    ) {
        (Some(a), Some(b)) => a != b,
        _ => false,
    }
}

// The desktop shell writes this snapshot separately. An older snapshot can
// indicate a pending restart, a newer one a rejected switch. Neither confirms it.
fn conflict(raw: &str) -> bool {
    let login_modified = path().ok().and_then(|p| p.metadata().ok()?.modified().ok());
    let path = super::ipc_client::snapshot_path();
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return false;
    };
    if !meta.is_file() || meta.len() > 65536 {
        return true;
    }
    if login_modified
        .zip(meta.modified().ok())
        .is_some_and(|(login, snapshot)| login > snapshot)
    {
        return false;
    }
    std::fs::read(path)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .is_none_or(|snapshot| mismatch(raw, &snapshot))
}

pub(super) fn login_state() -> (Option<String>, bool) {
    match current() {
        Ok((_, raw, id)) => (Some(id), conflict(&raw)),
        Err(_) => (None, false),
    }
}

pub(crate) fn status() -> (Option<String>, bool) {
    let (configured, conflict) = login_state();
    (configured.filter(|_| !conflict), conflict)
}

pub(crate) fn active() -> Option<String> {
    status().0
}

pub(super) fn archive(id: &str) -> Result<(), AppError> {
    let (_, raw, active) = current()?;
    if active != id || conflict(&raw) {
        return Err(super::failure("SESSION_CHANGED"));
    }
    crate::vault::write(SERVICE, id, &raw)
}

pub(super) fn update_archive(id: &str, stamp: &str) -> Result<bool, AppError> {
    let (_, raw, active) = current()?;
    if active != id || conflict(&raw) {
        return Err(super::failure("SESSION_CHANGED"));
    }
    validate_target(&raw, id, crate::util::now_ms())?;
    let saved = crate::vault::read(SERVICE, id)?;
    if super::standalone::identity_stamp().as_deref() != Some(stamp) || conflict(&raw) {
        return Err(super::failure("SESSION_CHANGED"));
    }
    if saved.as_deref() == Some(raw.as_str()) {
        return Ok(false);
    }
    crate::vault::write(SERVICE, id, &raw)?;
    Ok(true)
}

pub(super) fn forget(id: &str) -> Result<(), AppError> {
    crate::vault::remove(SERVICE, id)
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

#[derive(Debug, PartialEq)]
enum LoginState {
    Ready,
    NeedsRefresh,
}

fn has_desktop_token(value: &Value) -> bool {
    // WorkBuddy seals individual fields on disk. Preserve the envelope and
    // let the client or its runtime decode it for this machine.
    value.as_str().is_some_and(|token| !token.trim().is_empty())
        || (value["$wbEncrypted"].as_u64() == Some(1)
            && value["envelope"]
                .as_str()
                .is_some_and(|envelope| !envelope.is_empty() && envelope.len() <= 65536))
}

fn validate_target(raw: &str, id: &str, now: i64) -> Result<LoginState, AppError> {
    let value: Value = serde_json::from_str(raw).map_err(|_| super::failure("AUTH_REQUIRED"))?;
    if id_of(raw).as_deref() != Some(id) || !has_desktop_token(&value["auth"]["accessToken"]) {
        return Err(super::failure("AUTH_REQUIRED"));
    }
    let auth = &value["auth"];
    let deadline = now.saturating_add(5000) as f64;
    let refresh_until = auth["refreshExpiresAt"].as_f64();
    if refresh_until.is_some_and(|expiry| expiry > 0.0 && expiry <= now as f64) {
        return Err(super::failure("AUTH_EXPIRED"));
    }
    if auth["expiresAt"]
        .as_f64()
        .is_some_and(|expiry| expiry > deadline)
    {
        return Ok(LoginState::Ready);
    }
    if refresh_until.is_some_and(|expiry| expiry > deadline)
        && has_desktop_token(&auth["refreshToken"])
    {
        return Ok(LoginState::NeedsRefresh);
    }
    Err(super::failure("AUTH_EXPIRED"))
}

fn optional_file(file: &std::path::Path) -> Result<Option<String>, AppError> {
    match std::fs::symlink_metadata(file) {
        Ok(_) => read_owned(file).map(Some),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

pub(super) async fn switch(app: crate::desktop::AppHandle, id: &str) -> Result<(), AppError> {
    require_closed()?;
    let file = path()?;
    let marker = file.with_extension("info.logged-out");
    let logout = optional_file(&marker)?;
    let original = optional_file(&file)?;
    let login_unavailable = || {
        AppError::new(
            "DESKTOP_LOGIN_UNAVAILABLE",
            "该账号的 WorkBuddy 客户端登录备份不可用，请在 WorkBuddy 中重新登录此账号。",
        )
    };
    let target = crate::vault::read(SERVICE, id)?.ok_or_else(login_unavailable)?;
    let state =
        validate_target(&target, id, crate::util::now_ms()).map_err(|_| login_unavailable())?;
    if let Some(raw) = original.as_deref().filter(|_| logout.is_none()) {
        let previous = id_of(raw).ok_or_else(|| super::failure("SESSION_CHANGED"))?;
        if conflict(raw) {
            return Err(super::failure("SESSION_CHANGED"));
        }
        if previous == id {
            return Ok(());
        }
        // Never replace an archived login with an expired desktop session.
        if validate_target(raw, &previous, crate::util::now_ms()).is_ok() {
            crate::vault::write(SERVICE, &previous, raw)?;
        }
    }
    require_closed()?;
    if path()? != file || optional_file(&file)? != original || optional_file(&marker)? != logout {
        return Err(super::failure("SESSION_CHANGED"));
    }
    install_login(
        &file,
        &marker,
        &target,
        original.as_deref(),
        logout.is_some(),
    )?;
    let result = match state {
        LoginState::Ready => {
            let mut client = super::standalone::StandaloneClient::new(app);
            let summary = client.credits(false).await.map(|_| ());
            validate_switch(summary, async { client.identity().await.map(|_| ()) }).await
        }
        // The points bridge rejects expired access tokens locally. Only the
        // desktop client can renew its own session on next launch.
        LoginState::NeedsRefresh => Ok(()),
    };
    require_closed()?;
    if path()? != file
        || optional_file(&marker)?.is_some()
        || optional_file(&file)?.as_deref() != Some(&target)
    {
        return Err(super::failure("SESSION_CHANGED"));
    }
    if let Err(error) = result {
        if let Some(body) = logout {
            write_private(&marker, &body)?;
        }
        restore_login(&file, &target, original.as_deref())?;
        if matches!(error.code.as_str(), "AUTH_EXPIRED" | "AUTH_REQUIRED") {
            return Err(AppError::new(
                "DESKTOP_LOGIN_UNVERIFIED",
                "积分查询未能验证所选账号的登录，已恢复原登录。请在 WorkBuddy 中确认该账号的登录状态。",
            ));
        }
        return Err(error);
    }
    Ok(())
}

fn install_login(
    file: &std::path::Path,
    marker: &std::path::Path,
    target: &str,
    original: Option<&str>,
    logged_out: bool,
) -> Result<(), AppError> {
    write_private(file, target)?;
    if logged_out {
        if let Err(error) = std::fs::remove_file(marker) {
            restore_login(file, target, original)?;
            return Err(error.into());
        }
    }
    Ok(())
}

fn restore_login(
    file: &std::path::Path,
    target: &str,
    original: Option<&str>,
) -> Result<(), AppError> {
    if read_owned(file)? != target {
        return Err(super::failure("SESSION_CHANGED"));
    }
    match original {
        Some(body) => write_private(file, body),
        None => Ok(std::fs::remove_file(file)?),
    }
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
    fn switch_from_logged_out_then_back_and_forth_without_client() {
        use std::os::unix::fs::DirBuilderExt;
        let dir = std::env::temp_dir().join(format!("mn-switch-{:x}", rand::random::<u64>()));
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let file = dir.join("workbuddy-desktop.info");
        let marker = file.with_extension("info.logged-out");
        write_private(&marker, "expired").unwrap();
        install_login(&file, &marker, "A", None, true).unwrap();
        assert!(!marker.exists());
        for (from, to) in [("A", "B"), ("B", "A")] {
            assert_eq!(optional_file(&file).unwrap().as_deref(), Some(from));
            install_login(&file, &marker, to, Some(from), false).unwrap();
            assert_eq!(read_owned(&file).unwrap(), to);
        }
        restore_login(&file, "A", Some("B")).unwrap();
        assert_eq!(read_owned(&file).unwrap(), "B");
        assert!(restore_login(&file, "A", None).is_err());
        restore_login(&file, "B", None).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn expired_or_mismatched_target_is_rejected_before_switch() {
        let login =
            r#"{"account":{"uid":"123"},"auth":{"accessToken":"fixture","expiresAt":20000}}"#;
        let id = id_of(login).unwrap();
        assert!(validate_target(login, &id, 1000).is_ok());
        assert!(validate_target(login, "other", 1000).is_err());
        assert_eq!(
            validate_target(login, &id, 16000).unwrap_err().code,
            "AUTH_EXPIRED"
        );
    }

    #[test]
    fn desktop_renewal_window_is_independent_of_access_expiry() {
        let mut login = serde_json::json!({"account":{"uid":"123"},
            "auth":{"accessToken":"fixture","expiresAt":1000,
                "refreshToken":"fixture","refreshExpiresAt":30000}});
        let id = id_of(&login.to_string()).unwrap();
        let check = |v: &Value| validate_target(&v.to_string(), &id, 10000);
        assert_eq!(check(&login).unwrap(), LoginState::NeedsRefresh);
        assert!(validate_target(&login.to_string(), "other", 10000).is_err());
        login["auth"]["refreshToken"] = Value::Null;
        assert!(check(&login).is_err());
        login["auth"]["refreshToken"] = serde_json::json!("fixture");
        login["auth"]["refreshExpiresAt"] = serde_json::json!(10000);
        assert!(check(&login).is_err());
        login["auth"]["refreshExpiresAt"] = Value::Null;
        assert!(check(&login).is_err());
        login["auth"]["expiresAt"] = serde_json::json!(30000);
        assert_eq!(check(&login).unwrap(), LoginState::Ready);
    }

    #[test]
    fn protected_desktop_tokens_keep_their_account_and_expiry_checks() {
        let protected = serde_json::json!({"$wbEncrypted":1,"envelope":"Zml4dHVyZQ=="});
        let mut login = serde_json::json!({"account":{"uid":"123"},"auth":{
            "accessToken":protected,"refreshToken":protected,
            "expiresAt":30000,"refreshExpiresAt":40000
        }});
        let id = id_of(&login.to_string()).unwrap();
        assert_eq!(
            validate_target(&login.to_string(), &id, 10000).unwrap(),
            LoginState::Ready
        );
        assert!(validate_target(&login.to_string(), "other", 10000).is_err());
        assert_eq!(
            validate_target(&login.to_string(), &id, 30000).unwrap(),
            LoginState::NeedsRefresh
        );
        assert!(validate_target(&login.to_string(), &id, 40000).is_err());
        login["auth"]["accessToken"]["envelope"] = serde_json::json!("");
        assert!(validate_target(&login.to_string(), &id, 10000).is_err());
    }

    #[test]
    fn nickname_requires_a_fresh_matching_workspace() {
        let now = 1_800_000_000_000;
        let id = super::super::browser::account_id("12", "team");
        let mut data = serde_json::json!({"uid":12,"enterpriseId":"team","nickname":" New ","savedAt":now});
        assert_eq!(snapshot_name(&data, &id, now).unwrap().name, "New");
        for other in [("12", ""), ("12", "other"), ("13", "team")] {
            assert!(snapshot_name(&data, &super::super::browser::account_id(other.0, other.1), now).is_none());
        }
        assert!(snapshot_name(&data, &id, now + 31 * 86_400_000).is_none());
        assert!(snapshot_name(&data, &id, now - 1).is_none());
        data["nickname"] = serde_json::json!(" ");
        assert!(snapshot_name(&data, &id, now).is_none());
    }

    #[test]
    fn snapshot_detects_unapplied_switch() {
        let login = r#"{"account":{"uid":"123"}}"#;
        assert!(mismatch(login, &serde_json::json!({"primary":{"uid":456}})));
        assert!(!mismatch(
            login,
            &serde_json::json!({"primary":{"uid":123}})
        ));
        assert!(!mismatch(login, &serde_json::json!({})));
    }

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
