use super::query::{run_query, Transport};
use super::ipc_client;
use super::WorkBuddyResult;
use crate::error::AppError;
use crate::paths::workbuddy_query_script;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use crate::desktop::AppHandle;
use tokio::process::Command;

pub struct StandaloneClient {
    app: AppHandle,
    disposed: bool,
    identity_cache: Option<(String, String)>, // stamp → accountKey
}

/// workbuddy-standalone.js findRuntime.
pub async fn find_runtime() -> Option<(PathBuf, PathBuf)> {
    let home = dirs::home_dir()?;
    let mut apps = vec![PathBuf::from("/Applications/WorkBuddy.app")];
    apps.push(home.join("Applications/WorkBuddy.app"));
    for app in apps {
        let binary = app.join("Contents/MacOS/Electron");
        let root = app.join("Contents/Resources/app.asar");
        let Ok(exe) = tokio::fs::metadata(&binary).await else { continue };
        let Ok(archive) = tokio::fs::metadata(&root).await else { continue };
        if exe.is_file() && (archive.is_file() || archive.is_dir()) {
            return Some((binary, root));
        }
    }
    None
}

const AUTH_FILE: &str = "auth/workbuddy-desktop.info";

pub(super) fn shared_dir() -> Option<PathBuf> {
    let config = config_dir();
    if uses_config_auth(&config) {
        return Some(config);
    }
    dirs::home_dir().map(|home| home.join("Library/Application Support/CodeBuddyExtension/Data/Public"))
}

fn uses_config_auth(config: &std::path::Path) -> bool {
    let file = config.join(AUTH_FILE);
    // WorkBuddy falls back to the legacy path only before the new store has
    // any state. A logout or migration marker also takes precedence.
    [
        file.with_extension("info.logged-out"),
        file.with_extension("info.migrated"),
        file,
    ]
    .iter()
    .any(|path| match std::fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    })
}

#[cfg(test)]
mod auth_location_tests {
    use super::*;

    #[test]
    fn new_store_state_takes_precedence_over_legacy_login() {
        let root = std::env::temp_dir().join(format!(
            "meternest-workbuddy-path-{}-{}",
            std::process::id(),
            crate::util::now_ms(),
        ));
        let config = root.join("config");
        let legacy = root.join("legacy").join(AUTH_FILE);
        let current = config.join(AUTH_FILE);
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::create_dir_all(current.parent().unwrap()).unwrap();
        std::fs::write(&legacy, b"fixture").unwrap();

        let result = std::panic::catch_unwind(|| {
            assert!(!uses_config_auth(&config));
            for path in [
                current.clone(),
                current.with_extension("info.migrated"),
                current.with_extension("info.logged-out"),
            ] {
                std::fs::write(&path, b"fixture").unwrap();
                assert!(uses_config_auth(&config), "{}", path.display());
                std::fs::remove_file(path).unwrap();
            }
            assert!(legacy.is_file());
        });
        std::fs::remove_dir_all(root).unwrap();
        if let Err(error) = result {
            std::panic::resume_unwind(error);
        }
    }
}

pub(super) fn auth_path() -> Option<PathBuf> {
    shared_dir().map(|dir| dir.join(AUTH_FILE))
}

pub fn identity_stamp() -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let file = auth_path()?;
    if std::fs::exists(file.with_extension("info.logged-out")).ok()? {
        return None;
    }
    let stat = std::fs::symlink_metadata(file).ok()?;
    if !stat.is_file() {
        return None;
    }
    Some(format!(
        "{}:{}:{}:{}:{}:{}:{}",
        stat.dev(), stat.ino(), stat.mtime(), stat.mtime_nsec(), stat.ctime(), stat.ctime_nsec(), stat.len()
    ))
}

pub fn config_dir() -> PathBuf {
    std::env::var("WORKBUDDY_CONFIG_DIR")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".workbuddy")))
        .unwrap_or_else(|| PathBuf::from(".workbuddy"))
}

impl StandaloneClient {
    pub fn new(app: AppHandle) -> Self {
        StandaloneClient { app, disposed: false, identity_cache: None }
    }

    /// workbuddy-standalone.js read(kind, expectedAccountKey).
    pub async fn read(&mut self, kind: &str, expected_account_key: Option<&str>) -> Result<WorkBuddyResult, AppError> {
        if self.disposed {
            return Err(AppError::message("WorkBuddy 查询已取消"));
        }
        let runtime = find_runtime().await;
        if self.disposed {
            return Err(AppError::message("WorkBuddy 查询已取消"));
        }
        let runtime = match runtime {
            Some(runtime) => runtime,
            None => {
                if matches!(kind, "credits" | "summary") {
                    return ipc_client::read(&self.app, kind == "summary").await.map(WorkBuddyResult::Credits);
                }
                return Err(super::failure("UNSUPPORTED_RUNTIME"));
            }
        };
        self.run_query(kind, expected_account_key, &runtime).await
    }

    async fn run_query(&mut self, kind: &str, expected_account_key: Option<&str>, runtime: &(PathBuf, PathBuf)) -> Result<WorkBuddyResult, AppError> {
        let script = workbuddy_query_script(&self.app).ok_or_else(|| super::failure("UNSUPPORTED_RUNTIME"))?;
        let home = dirs::home_dir().ok_or_else(|| super::failure("UNSUPPORTED_RUNTIME"))?;
        let mut env: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        for key in ["HOME", "PATH", "TMPDIR", "TMP"] {
            if let Ok(value) = std::env::var(key) {
                env.insert(key.to_string(), value);
            }
        }
        env.insert("ELECTRON_RUN_AS_NODE".to_string(), "1".to_string());
        let child = Command::new(&runtime.0)
            .arg(&script)
            .current_dir(&home)
            .env_clear()
            .envs(&env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| super::failure("UNSUPPORTED_RUNTIME"))?;
        let payload = json!({
            "root": runtime.1,
            "sharedDir": shared_dir(),
            "configDir": config_dir(),
            "kind": kind,
            "expectedAccountKey": expected_account_key,
        });
        let transport = Transport::new(child)?;
        run_query(transport, payload, kind).await
    }

    /// workbuddy-standalone.js identity(): stat-stamped account key cache.
    pub async fn identity(&mut self) -> Result<(String, String), AppError> {
        if self.disposed {
            return Err(super::failure("AUTH_REQUIRED"));
        }
        let stamp = identity_stamp().ok_or_else(|| super::failure("AUTH_REQUIRED"))?;
        if let Some((cached, account_key)) = &self.identity_cache {
            if cached == &stamp {
                return Ok((account_key.clone(), stamp));
            }
        }
        let key = match self.read("identity", None).await? {
            WorkBuddyResult::Identity { account_key } => account_key,
            _ => return Err(super::failure("UNSUPPORTED_RUNTIME")),
        };
        if identity_stamp().as_deref() != Some(stamp.as_str()) {
            return Err(super::failure("SESSION_CHANGED"));
        }
        self.identity_cache = Some((stamp.clone(), key.clone()));
        Ok((key, stamp))
    }

    pub async fn credits(&mut self, include_details: bool) -> Result<WorkBuddyResult, AppError> {
        let kind = if include_details { "credits" } else { "summary" };
        match self.read(kind, None).await {
            Ok(result) => Ok(result),
            Err(error) => {
                // Only capability/version failures use IPC when the desktop is
                // running. Expired/revoked credentials never trigger fallback.
                if !self.disposed && error.code == "UNSUPPORTED_RUNTIME" {
                    match ipc_client::read(&self.app, !include_details).await {
                        Ok(value) => Ok(WorkBuddyResult::Credits(value)),
                        Err(_) => Err(error),
                    }
                } else {
                    Err(error)
                }
            }
        }
    }

    pub async fn models(&mut self) -> Result<Vec<Value>, AppError> {
        match self.read("models", None).await? {
            WorkBuddyResult::Models(models) => Ok(models),
            _ => Err(super::failure("UNSUPPORTED_RUNTIME")),
        }
    }

    pub async fn checkin_status(&mut self, expected: &str) -> Result<WorkBuddyResult, AppError> {
        self.read("checkin-status", Some(expected)).await
    }

    pub async fn checkin(&mut self, expected: &str) -> Result<WorkBuddyResult, AppError> {
        self.read("checkin", Some(expected)).await
    }

}
