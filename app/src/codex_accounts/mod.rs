pub(crate) mod subscription;
mod login;
pub(crate) type BrowserLogin = (tokio::sync::watch::Receiver<bool>, crate::core::CoreHandle);
pub(crate) mod quota;
pub(crate) mod storage;

use crate::automations::codex_client::{codex_home, credentials_from_json, read_owned};
use crate::error::AppError;
use crate::monitor::local_client::read_codex_at;
use crate::util::jwt_decode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use storage::{saved_read, saved_remove, saved_write, NativeStore};
use tokio::sync::Mutex;

static ACCOUNT_OPERATION: Mutex<()> = Mutex::const_new(());

#[derive(Clone, Deserialize, Serialize)]
struct Account {
    id: String,
    email: String,
    plan: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subscription_until: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<PathBuf>,
    #[serde(default)]
    needs_login: bool,
}

impl Account {
    fn from_auth(raw: &str) -> Result<Self, AppError> {
        let identity = credentials_from_json(raw, false)?;
        let auth: Value = serde_json::from_str(raw).map_err(|_| missing())?;
        let claims = jwt_decode(auth["tokens"]["id_token"].as_str().unwrap_or(""));
        let email = claims["email"].as_str()
            .filter(|email| !email.is_empty()).unwrap_or(&identity.account_id).to_owned();
        let plan = claims["https://api.openai.com/auth"]["chatgpt_plan_type"].as_str().unwrap_or("");
        let plan = match plan {
            "free" => "Free",
            "plus" => "Plus",
            "pro" => "Pro",
            "team" | "business" => "Business",
            "enterprise" => "Enterprise",
            "edu" => "Edu",
            other => other,
        }.to_owned();
        let subscription_date = |token: &Value| {
            let field = &token["https://api.openai.com/auth"]["chatgpt_subscription_active_until"];
            if let Some(date) = field.as_str().and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok()) {
                return Some(date.timestamp_millis());
            }
            let number = field.as_i64().or_else(|| field.as_str()?.parse().ok())?;
            let ms = if number < 10_000_000_000 { number.checked_mul(1000)? } else { number };
            chrono::DateTime::from_timestamp_millis(ms).map(|date| date.timestamp_millis())
        };
        let subscription_until = subscription_date(&claims).or_else(|| {
            subscription_date(&jwt_decode(auth["tokens"]["access_token"].as_str()?))
        });
        Ok(Self {
            id: identity.account_key, email, plan, subscription_until, source: None,
            needs_login: auth["tokens"]["refresh_token"].as_str().is_none_or(str::is_empty),
        })
    }

    fn inherit_subscription(&mut self, prior: &Account) {
        if self.subscription_until.is_none_or(|until| until <= crate::util::now_ms())
            && self.id == prior.id && self.plan == prior.plan
        {
            self.subscription_until = self.subscription_until.max(prior.subscription_until);
        }
    }

    fn view(&self, active: Option<&str>) -> Value {
        json!({
            "id": self.id, "email": self.email, "plan": self.plan,
            "active": active == Some(&self.id), "needsLogin": self.needs_login,
            "subscriptionUntil": self.subscription_until,
        })
    }
}

fn missing() -> AppError {
    AppError::new("AUTH_REQUIRED", "该账号需要重新登录。")
}

fn changed() -> AppError {
    AppError::message("本机 Codex 登录已变化，请重新检测后再切换。")
}

fn do_not_interrupt() -> Result<(), AppError> {
    use objc2_app_kit::NSRunningApplication;
    use objc2_foundation::NSString;
    let ids = ["com.openai.codex", "com.openai.chat"];
    if ids.iter().any(|id| {
        !NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(id)).is_empty()
    }) {
        return Err(AppError::message("请先保存任务并退出 Codex 客户端，再切换账号。"));
    }
    Ok(())
}

/// Codex homes known by name, at most one level down in profile containers.
fn homes(user_home: &Path, primary: &Path) -> Vec<PathBuf> {
    let canonical = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let mut found = vec![canonical(primary)];
    let mut seen = HashSet::from([found[0].clone()]);
    let is_profile = |path: &Path| path.join("auth.json").is_file() || path.join("sessions").is_dir();
    let actual_dirs = |dir: &Path| {
        std::fs::read_dir(dir).into_iter().flatten().flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| (entry.file_name(), entry.path())).collect::<Vec<_>>()
    };
    let mut roots = vec![canonical(user_home)];
    if let Some(parent) = primary.parent() {
        let parent = canonical(parent);
        if !roots.contains(&parent) {
            roots.push(parent);
        }
    }
    for root in roots {
        let mut candidates = Vec::new();
        for (name, path) in actual_dirs(&root) {
            let name = name.to_string_lossy();
            if !name.trim_start_matches('.').to_ascii_lowercase().starts_with("codex") {
                continue;
            }
            if is_profile(&path) {
                candidates.push(path);
            } else {
                candidates.extend(actual_dirs(&path).into_iter().map(|(_, path)| path).filter(|path| is_profile(path)));
            }
        }
        candidates.sort();
        for candidate in candidates {
            let candidate = canonical(&candidate);
            if seen.insert(candidate.clone()) {
                found.push(candidate);
            }
        }
    }
    found
}

fn read_home(home: &Path) -> Result<Option<String>, AppError> {
    NativeStore::open(home)?.read()
}

fn discovered(profile_homes: &[PathBuf], primary_raw: Option<&str>) -> Vec<Account> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for (index, path) in profile_homes.iter().enumerate() {
        let other;
        let raw = if index == 0 {
            primary_raw
        } else {
            other = read_home(path).ok().flatten();
            other.as_deref()
        };
        let Some(mut account) = raw.and_then(|raw| Account::from_auth(raw).ok()) else { continue };
        if seen.insert(account.id.clone()) {
            account.source = Some(path.clone());
            result.push(account);
        }
    }
    result
}

struct Catalog {
    store: crate::store::Store,
    profile_homes: Vec<PathBuf>,
}

impl Catalog {
    fn current(&self) -> Result<Option<String>, AppError> {
        read_home(&self.profile_homes[0])
    }

    fn accounts(&self) -> Vec<Account> {
        serde_json::from_value(self.store.get("accounts")).unwrap_or_default()
    }

    fn save(&mut self, accounts: &[Account]) -> Result<(), AppError> {
        self.store.set("accounts", json!(accounts))
    }

    fn list(&mut self, persist_dates: bool) -> Result<Value, AppError> {
        let current = self.current()?;
        let active = current.as_deref().and_then(|raw| Account::from_auth(raw).ok());
        let found = discovered(&self.profile_homes, current.as_deref());
        let active_id = active.as_ref().map(|entry| entry.id.as_str());
        let mut accounts = self.accounts();
        let mut saved = Vec::with_capacity(accounts.len());
        let mut updated = false;
        for account in &mut accounts {
            let entry = found.iter().find(|candidate| candidate.id == account.id);
            let mut view = entry.cloned().unwrap_or_else(|| account.clone());
            if active_id != Some(account.id.as_str()) {
                let no_local_login = entry.is_none_or(|candidate| candidate.needs_login);
                let archived = no_local_login && !account.needs_login && storage::saved_exists(&account.id)?;
                view.needs_login = account.needs_login || (no_local_login && !archived);
            }
            // A native refresh can omit the plan date, including on the active account.
            view.inherit_subscription(account);
            if view.subscription_until.is_none_or(|until| until <= crate::util::now_ms()) && !matches!(view.plan.as_str(), "" | "Free") {
                if let Some(prior) = saved_read(&account.id).ok().flatten()
                    .and_then(|raw| Account::from_auth(&raw).ok())
                {
                    view.inherit_subscription(&prior);
                }
            }
            if let Some(until) = view.subscription_until {
                if account.subscription_until != Some(until) {
                    account.subscription_until = Some(until);
                    updated = true;
                }
            }
            saved.push(view.view(active_id));
        }
        if updated && persist_dates {
            self.save(&accounts)?;
        }
        let pending = found.iter().filter(|candidate| !accounts.iter().any(|a| a.id == candidate.id))
            .map(|a| a.view(active_id)).collect::<Vec<_>>();
        Ok(json!({"accounts": saved, "detected": pending}))
    }

    fn import(&mut self, id: &str) -> Result<bool, AppError> {
        let current = self.current()?;
        let account = discovered(&self.profile_homes, current.as_deref()).into_iter()
            .find(|entry| entry.id == id).ok_or_else(changed)?;
        let mut accounts = self.accounts();
        if !accounts.iter().any(|entry| entry.id == id) {
            if account.source.as_deref() == Some(self.profile_homes[0].as_path()) {
                if let Some(raw) = current.as_deref() {
                    saved_write(id, raw)?;
                }
            }
            accounts.push(account);
            self.save(&accounts)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn remove(&mut self, id: &str) -> Result<(), AppError> {
        let mut accounts = self.accounts();
        let Some(index) = accounts.iter().position(|a| a.id == id) else { return Ok(()) };
        if self.current()?.as_deref().and_then(|raw| Account::from_auth(raw).ok()).is_some_and(|a| a.id == id) {
            return Err(AppError::message("请先切换到其他账号，再移除当前登录账号。"));
        }
        let previous = accounts.clone();
        accounts.remove(index);
        self.save(&accounts)?;
        if let Err(error) = saved_remove(id) {
            self.save(&previous)?;
            return Err(error);
        }
        Ok(())
    }

    async fn sign_in(&mut self, id: Option<&str>, proxy: &str, cancel: BrowserLogin) -> Result<(bool, String, bool), AppError> {
        let native = NativeStore::open(&self.profile_homes[0])?;
        let current = native.read()?;
        let is_active = |target| current.as_deref().and_then(|raw| Account::from_auth(raw).ok())
            .is_some_and(|a| a.id == target);
        if id.is_some_and(is_active) {
            do_not_interrupt()?;
        }
        let profile = login::Profile::create()?;
        login::sign_in(&profile.0, proxy, cancel).await?;
        let raw = read_owned(&profile.0.join("auth.json")).map_err(|_| missing())?;
        let account = Account::from_auth(&raw)?;
        let signed_id = account.id.clone();
        if id.is_some_and(|id| account.id != id) {
            return Err(AppError::message("浏览器登录的账号或工作区与所选账号不一致。"));
        }
        let mut accounts = self.accounts();
        let added = id.is_none() && !accounts.iter().any(|entry| entry.id == signed_id);
        if is_active(account.id.as_str()) {
            if id.is_none() {
                return Err(AppError::message("该账号已在本机 Codex 登录，请从本机列表导入。"));
            }
            do_not_interrupt()?;
            if NativeStore::open(&self.profile_homes[0])? != native {
                return Err(changed());
            }
            saved_write(&account.id, &raw)?;
            upsert(&mut accounts, account);
            self.save(&accounts)?;
            native.replace(current.as_deref(), &raw)?;
            return Ok((true, signed_id, false));
        }
        saved_write(&account.id, &raw)?;
        upsert(&mut accounts, account);
        self.save(&accounts)?;
        Ok((false, signed_id, added))
    }

    async fn switch(&mut self, id: &str, proxy: &str, plan: &crate::client_proxy::SwitchPlan) -> Result<bool, AppError> {
        let mut accounts = self.accounts();
        let target = accounts.iter().find(|a| a.id == id).cloned().ok_or_else(changed)?;
        let primary = &self.profile_homes[0];
        if !primary.exists() {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().mode(0o700).create(primary)?;
        }
        let native = NativeStore::open(primary)?;
        let current = native.read()?;
        let previous = current.as_deref().map(Account::from_auth).transpose()?;
        if previous.as_ref().is_some_and(|account| account.id == id) {
            return Ok(false);
        }
        let source = self.profile_homes.iter().skip(1).find_map(|home| {
            let raw = read_home(home).ok().flatten()?;
            Account::from_auth(&raw).ok().filter(|account| account.id == id)?;
            Some((home, raw))
        });
        let archive = saved_read(id)?;
        let raw = match (source.as_ref(), archive.as_deref()) {
            (Some((_, raw)), Some(saved)) if last_refresh(saved) > last_refresh(raw) => saved,
            (Some((_, raw)), _) => raw,
            (None, Some(saved)) => saved,
            (None, None) => {
                mark_lapsed(&mut accounts, id);
                self.save(&accounts)?;
                return Err(missing());
            }
        };
        let parsed = Account::from_auth(raw)?;
        if parsed.id != target.id || parsed.needs_login {
            mark_lapsed(&mut accounts, id);
            self.save(&accounts)?;
            return Err(missing());
        }
        let profile = login::Profile::create()?;
        let staged_auth = profile.0.join("auth.json");
        storage::write_private(&staged_auth, raw)?;
        let checked = read_codex_at(proxy, Some(&profile.0)).await;
        let verified = read_owned(&staged_auth)?;
        let selected = Account::from_auth(&verified)?;
        if selected.id != id {
            return Err(changed());
        }
        if verified != raw {
            // The official client may have rotated the login during validation.
            // Preserve that newer credential even if the quota query failed.
            if let Some((home, original)) = source.as_ref().filter(|(_, original)| original == raw) {
                NativeStore::open(home)?.replace(Some(original), &verified)?;
            }
            saved_write(id, &verified)?;
        }
        match checked {
            Ok(value) if matches!(value["status"].as_str(), Some("ready" | "unavailable")) => {}
            Ok(_) => {
                mark_lapsed(&mut accounts, id);
                self.save(&accounts)?;
                return Err(missing());
            }
            Err(error) if error.code == "CODEX_AUTH_LAPSED" => {
                mark_lapsed(&mut accounts, id);
                self.save(&accounts)?;
                return Err(missing());
            }
            Err(error) => return Err(AppError::message(crate::monitor::local_client::codex_failure_message(&error))),
        }
        // Avoid closing a session that changed during target validation.
        if NativeStore::open(primary)? != native || native.read()? != current {
            return Err(changed());
        }
        plan.prepare().await?;
        do_not_interrupt()?;
        if NativeStore::open(&self.profile_homes[0])? != native || native.read()? != current {
            return Err(changed());
        }
        if let (Some(mut old), Some(raw)) = (previous, current.as_deref()) {
            old.source = accounts.iter().find(|entry| entry.id == old.id).and_then(|entry| entry.source.clone());
            if let Some(home) = old.source.as_ref().filter(|home| {
                home.as_path() != self.profile_homes[0] && self.profile_homes.contains(home)
            }) {
                let store = NativeStore::open(home)?;
                if let Some(other) = store.read()?.filter(|other| {
                    last_refresh(raw) > last_refresh(other)
                        && Account::from_auth(other).is_ok_and(|account| account.id == old.id)
                }) {
                    store.replace(Some(&other), raw)?;
                }
            }
            saved_write(&old.id, raw)?;
            upsert(&mut accounts, old);
        }
        let mut selected = selected;
        selected.source = target.source;
        upsert(&mut accounts, selected);
        self.save(&accounts)?;
        do_not_interrupt()?;
        native.replace(current.as_deref(), &verified)?;
        Ok(true)
    }
}

fn last_refresh(raw: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    let value: Value = serde_json::from_str(raw).ok()?;
    chrono::DateTime::parse_from_rfc3339(value["last_refresh"].as_str()?).ok()
}

fn mark_lapsed(accounts: &mut [Account], id: &str) {
    if let Some(account) = accounts.iter_mut().find(|a| a.id == id) {
        account.needs_login = true;
    }
}

fn upsert(accounts: &mut Vec<Account>, mut account: Account) {
    if let Some(existing) = accounts.iter_mut().find(|entry| entry.id == account.id) {
        account.inherit_subscription(existing);
        *existing = account;
    } else {
        accounts.push(account);
    }
}

pub enum Operation {
    List,
    Import(String),
    Add,
    Relogin(String),
    Switch(String, Option<i32>),
    Remove(String),
}

impl Operation {
    // Background quota checks hold the lock across network requests. Lists
    // can still read the catalog, but must never write back a stale snapshot.
    fn acquire(&self) -> Result<Option<tokio::sync::MutexGuard<'static, ()>>, AppError> {
        match ACCOUNT_OPERATION.try_lock() {
            Ok(guard) => Ok(Some(guard)),
            Err(_) if matches!(self, Self::List) => Ok(None),
            Err(_) => Err(AppError::message("账号操作进行中，请稍候。")),
        }
    }

    pub fn browser_login(&self) -> bool {
        matches!(self, Self::Add | Self::Relogin(_))
    }

    pub fn changes_native(&self) -> bool {
        matches!(self, Self::Relogin(_) | Self::Switch(..))
    }
}

pub async fn run(
    plan: Option<&crate::client_proxy::SwitchPlan>,
    path: PathBuf, proxy: String, operation: Operation, cancel: Option<BrowserLogin>,
) -> (Result<Value, AppError>, bool, Option<(String, bool)>) {
    let mut changed_native = false;
    let mut sync_id = None;
    let result = async {
        let guard = operation.acquire()?;
        let user_home = dirs::home_dir().ok_or_else(|| AppError::message("无法定位用户目录"))?;
        let mut catalog = Catalog {
            store: crate::store::Store::open_at(path)?,
            profile_homes: homes(&user_home, &codex_home()),
        };
        match operation {
            Operation::List => {}
            Operation::Import(id) => {
                let added = catalog.import(&id)?;
                sync_id = Some((id, added));
            }
            Operation::Add | Operation::Relogin(_) => {
                let id = match &operation {
                    Operation::Relogin(id) => Some(id.as_str()),
                    _ => None,
                };
                let cancel = cancel.ok_or_else(|| AppError::message("无效的账号操作。"))?;
                let (changed, signed_id, added) = catalog.sign_in(id, &proxy, cancel).await?;
                changed_native = changed;
                sync_id = Some((signed_id, added));
            }
            Operation::Switch(id, _) => changed_native = catalog.switch(&id, &proxy, plan.ok_or_else(changed)?).await?,
            Operation::Remove(id) => catalog.remove(&id)?,
        }
        catalog.list(guard.is_some())
    }.await;
    (result, changed_native, sync_id)
}

pub fn saved_accounts(path: PathBuf) -> Result<Value, AppError> {
    let store = crate::store::Store::open_at(path)?;
    let accounts: Vec<Account> = serde_json::from_value(store.get("accounts")).unwrap_or_default();
    Ok(json!(accounts.iter().map(|a| a.view(None)).collect::<Vec<_>>()))
}

pub struct AutomationProfile {
    profile: login::Profile,
    id: String,
    native: NativeStore,
    source: Option<(NativeStore, String)>,
    original: String,
    _lock: tokio::sync::MutexGuard<'static, ()>,
}

impl AutomationProfile {
    pub async fn open(path: PathBuf, id: &str) -> Result<Self, AppError> {
        let lock = ACCOUNT_OPERATION.try_lock().map_err(|_| crate::automations::action_error("SESSION_CHANGED"))?;
        let user_home = dirs::home_dir().ok_or_else(missing)?;
        let catalog = Catalog {
            store: crate::store::Store::open_at(path)?,
            profile_homes: homes(&user_home, &codex_home()),
        };
        let target = catalog.accounts().into_iter().find(|a| a.id == id).ok_or_else(changed)?;
        if target.needs_login {
            return Err(missing());
        }
        let native = NativeStore::open(&catalog.profile_homes[0])?;
        let source = catalog.profile_homes.iter().skip(1).find_map(|home| {
            let store = NativeStore::open(home).ok()?;
            let raw = store.read().ok().flatten()?;
            Account::from_auth(&raw).ok().filter(|a| a.id == id)?;
            Some((store, raw))
        });
        let archived = saved_read(id)?;
        let original = match (&source, archived) {
            (Some((_, raw)), saved) if last_refresh(raw) >= saved.as_deref().and_then(last_refresh) => raw.clone(),
            (_, Some(saved)) => saved,
            _ => return Err(missing()),
        };
        if !Account::from_auth(&original).is_ok_and(|a| a.id == id && !a.needs_login) {
            return Err(missing());
        }
        let source = source.filter(|(_, raw)| raw == &original);
        let profile = login::Profile::create()?;
        storage::write_private(&profile.0.join("auth.json"), &original)?;
        let staged = Self { profile, id: id.into(), native, source, original, _lock: lock };
        staged.check_inactive()?;
        Ok(staged)
    }

    pub fn check_inactive(&self) -> Result<(), AppError> {
        if NativeStore::open(&codex_home())? != self.native {
            return Err(crate::automations::action_error("SESSION_CHANGED"));
        }
        if let Some(current) = self.native.read()? {
            fn refresh_token(raw: &str) -> Option<String> {
                let auth: Value = serde_json::from_str(raw).ok()?;
                auth["tokens"]["refresh_token"].as_str().filter(|token| !token.is_empty()).map(str::to_owned)
            }
            let background_token = refresh_token(&self.original);
            if Account::from_auth(&current).is_ok_and(|a| a.id == self.id)
                || background_token.is_some() && background_token == refresh_token(&current) {
                return Err(crate::automations::action_error("SESSION_CHANGED"));
            }
        }
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.profile.0
    }

    pub async fn quota(&mut self, proxy: &str) -> Result<Value, AppError> {
        self.check_inactive()?;
        let started_at = crate::util::now_ms();
        let result = read_codex_at(proxy, Some(self.path())).await;
        let completed_at = crate::util::now_ms();
        let current = read_owned(&self.path().join("auth.json"))?;
        if !Account::from_auth(&current).is_ok_and(|a| a.id == self.id) {
            return Err(crate::automations::action_error("SESSION_CHANGED"));
        }
        if current != self.original {
            saved_write(&self.id, &current)?;
            if let Some((store, raw)) = self.source.as_mut() {
                store.replace(Some(raw), &current)?;
                *raw = current.clone();
            }
            self.original = current;
        }
        self.check_inactive()?;
        result.map(|mut quota| {
            quota["quotaSample"] = json!({"startedAt":started_at, "completedAt":completed_at});
            quota
        }).map_err(|error| {
            let mut display = crate::automations::action_error(if error.code == "CODEX_AUTH_LAPSED" {
                "AUTH_EXPIRED"
            } else {
                "CODEX_QUOTA_UNAVAILABLE"
            });
            display.quota_diagnostic = Some(quota::failure_result(&error));
            display
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

    fn auth(workspace: &str) -> String {
        let claims = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&json!({
            "email": "fixture@example.test", "sub": "fixture",
            "https://api.openai.com/auth": {
                "chatgpt_plan_type": "plus",
                "chatgpt_subscription_active_until": "2099-12-16T00:00:00Z"
            }
        })).unwrap());
        json!({
            "auth_mode": "chatgpt",
            "tokens": {"id_token": format!("header.{claims}.signature"),
                "account_id": workspace, "access_token": "fixture-access", "refresh_token": "fixture-refresh"}
        }).to_string()
    }

    #[test]
    fn active_plan_date_survives_missing_claim_but_never_crosses_plans_or_accounts() {
        let previous = Account::from_auth(&auth("personal")).unwrap();
        let mut current = previous.clone();
        current.subscription_until = None;
        let mut accounts = vec![previous.clone()];
        upsert(&mut accounts, current.clone());
        assert_eq!(accounts[0].subscription_until, previous.subscription_until);
        current.plan = "Free".into();
        current.inherit_subscription(&previous);
        assert_eq!(current.subscription_until, None);
        current.plan = previous.plan.clone();
        current.id = "different".into();
        current.inherit_subscription(&previous);
        assert_eq!(current.subscription_until, None);
    }

    #[test]
    fn stale_date_uses_newer_same_plan_record_and_preserves_history() {
        let saved = Account::from_auth(&auth("personal")).unwrap();
        let mut current = saved.clone();
        current.subscription_until = Some(1_700_000_000_000);
        let mut missing = current.clone();
        missing.subscription_until = None;
        current.inherit_subscription(&missing);
        assert_eq!(current.subscription_until, Some(1_700_000_000_000));
        current.inherit_subscription(&saved);
        assert_eq!(current.subscription_until, saved.subscription_until);
    }

    #[test]
    fn read_only_list_displays_new_dates_without_writing_back() {
        let fixture = login::Profile::create().unwrap();
        let primary = fixture.0.join(".codex");
        std::fs::create_dir_all(&primary).unwrap();
        let raw = auth("personal");
        storage::write_private(&primary.join("auth.json"), &raw).unwrap();
        let mut catalog = Catalog {
            store: crate::store::Store::open_at(fixture.0.join("accounts.json")).unwrap(),
            profile_homes: vec![primary],
        };
        let mut account = Account::from_auth(&raw).unwrap();
        let until = account.subscription_until.take();
        catalog.save(&[account]).unwrap();
        let busy = ACCOUNT_OPERATION.try_lock().unwrap();
        assert!(Operation::Remove(String::from("fixture")).acquire().is_err());
        let guard = Operation::List.acquire().unwrap();
        assert!(guard.is_none());
        let snapshot = catalog.list(guard.is_some()).unwrap();
        drop(busy);
        assert_eq!(snapshot["accounts"][0]["active"], true);
        assert_eq!(catalog.accounts()[0].subscription_until, None);
        assert_eq!(catalog.list(true).unwrap(), snapshot);
        assert_eq!(catalog.accounts()[0].subscription_until, until);
    }

    #[test]
    fn groups_by_workspace_and_hides_imported_accounts_without_exposing_tokens() {
        let fixture = login::Profile::create().unwrap();
        let primary = fixture.0.join(".codex");
        let alternate = fixture.0.join(".codex-profiles/team");
        let duplicate = fixture.0.join(".codex-copy");
        for (directory, workspace) in [(&primary, "personal"), (&alternate, "team"), (&duplicate, "personal")] {
            std::fs::create_dir_all(directory).unwrap();
            storage::write_private(&directory.join("auth.json"), &auth(workspace)).unwrap();
        }
        let mut catalog = Catalog {
            store: crate::store::Store::open_at(fixture.0.join("accounts.json")).unwrap(),
            profile_homes: homes(&fixture.0, &primary),
        };
        let first = catalog.list(true).unwrap();
        let pending = first["detected"].as_array().unwrap();
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0]["active"], true);
        assert_eq!(pending[0]["subscriptionUntil"], chrono::DateTime::parse_from_rfc3339("2099-12-16T00:00:00Z").unwrap().timestamp_millis());
        assert_eq!(pending[0]["email"], pending[1]["email"]);
        assert_ne!(pending[0]["id"], pending[1]["id"]);
        let team = pending[1]["id"].as_str().unwrap();
        assert!(catalog.import(team).unwrap());
        assert!(!catalog.import(team).unwrap());
        let after = catalog.list(true).unwrap();
        assert_eq!(after["accounts"].as_array().unwrap().len(), 1);
        assert_eq!(after["accounts"][0]["id"], team);
        assert_eq!(after["detected"].as_array().unwrap().len(), 1);
        let contents = std::fs::read_to_string(fixture.0.join("accounts.json")).unwrap();
        assert!(!contents.contains("fixture-refresh"));
        assert!(!contents.contains("fixture-access"));
        let active = Account::from_auth(&auth("personal")).unwrap();
        let mut saved = catalog.accounts();
        saved.push(active);
        catalog.save(&saved).unwrap();
        assert_eq!(catalog.list(true).unwrap()["detected"], json!([]));
    }

    #[test]
    fn stale_native_snapshot_does_not_overwrite_a_new_login() {
        let fixture = login::Profile::create().unwrap();
        let store = NativeStore::open(&fixture.0).unwrap();
        let old = auth("old");
        let latest = auth("current");
        store.replace(None, &old).unwrap();
        store.replace(Some(&old), &latest).unwrap();
        assert!(store.replace(Some(&old), &auth("other")).is_err());
        assert_eq!(store.read().unwrap().as_deref(), Some(latest.as_str()));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(fixture.0.join("auth.json")).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
