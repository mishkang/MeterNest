use super::browser::{self, Session};
use crate::core::Core;
use crate::error::AppError;
use crate::util::{beijing_day, now_ms};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use tokio::sync::watch;

const CATALOG: &str = "workBuddyAccounts";
pub(crate) const SERVICE: &str = "MeterNest WorkBuddy Accounts";

#[derive(Default)]
pub(crate) struct State {
    busy: HashSet<String>,
    pub(crate) switching: bool,
    archived_desktop_stamp: Option<String>,
    login: Option<Login>,
    next: BTreeMap<String, i64>,
}

struct Login {
    cancel: watch::Sender<bool>,
    url: Option<String>,
    replacing: Option<String>,
    saving: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Account {
    name: String,
    name_at: i64,
    notify: bool,
    daily: bool,
    balance: Value,
    at: i64,
    error: String,
    needs_login: bool,
    browser_authorized: bool,
    desktop_saved: bool,
    // Recheck flags from validators that rejected protected desktop tokens.
    #[serde(rename = "desktop_backup_unavailable_v2")]
    desktop_lapsed: bool,
    day: String,
    checkin: Value,
}

pub(super) async fn read_session(id: String) -> Result<Session, AppError> {
    tokio::task::spawn_blocking(move || {
        let raw = crate::vault::read(SERVICE, &id)?
            .ok_or_else(|| super::failure("AUTH_EXPIRED"))?;
        serde_json::from_str(&raw).map_err(|_| super::failure("AUTH_EXPIRED"))
    })
    .await
    .map_err(|_| super::failure("NETWORK_ERROR"))?
}

pub(super) async fn save_session(id: String, session: &Session) -> Result<(), AppError> {
    let raw = serde_json::to_string(session).map_err(serialization_error)?;
    tokio::task::spawn_blocking(move || {
        crate::vault::write(SERVICE, &id, &raw)
    })
    .await
    .map_err(|_| super::failure("NETWORK_ERROR"))?
}

fn serialization_error(_: serde_json::Error) -> AppError {
    AppError::message("无法保存 WorkBuddy 账号设置。")
}

fn catalog(core: &Core) -> BTreeMap<String, Account> {
    serde_json::from_value(core.store.get(CATALOG)).unwrap_or_default()
}

pub(crate) use super::desktop_accounts::active as desktop_id;

impl Account {
    fn set_name(&mut self, name: String, at: i64) {
        self.name = name;
        self.name_at = at;
        if self.balance.is_object() {
            self.balance["identity"] = json!(self.name);
        }
    }

    fn set_balance(&mut self, mut balance: Value) {
        // A list refresh may have renamed this account while the request ran.
        if balance.is_object() && !self.name.is_empty() && (self.browser_authorized || self.name_at > 0) {
            balance["identity"] = json!(self.name);
        }
        self.balance = balance;
        self.at = now_ms();
    }

    fn apply_nickname(&mut self, profile: super::desktop_accounts::Nickname) -> bool {
        if profile.saved_at <= self.name_at {
            return false;
        }
        let mut name = profile.name;
        if profile.enterprise {
            if let Some((_, workspace)) = self.name.rsplit_once(" · ") {
                name.push_str(" · ");
                name.push_str(workspace);
            }
        }
        self.set_name(name, profile.saved_at);
        true
    }
}

pub(crate) fn sync_desktop_name(core: &mut Core) {
    if core.workbuddy_accounts.switching { return; }
    let Some(id) = desktop_id() else { return };
    let mut rows = catalog(core);
    let Some(row) = rows.get_mut(&id) else { return };
    let Some(profile) = super::desktop_accounts::cached_name(&id) else { return };
    let old = row.name.clone();
    if !row.apply_nickname(profile) { return; }
    let changed = old != row.name;
    if let Err(error) = core.store.set(CATALOG, json!(rows)) {
        eprintln!("MeterNest: could not save WorkBuddy nickname: {error}");
    } else if changed {
        emit(core, "");
        crate::monitor::publish(core);
    }
}

pub(crate) fn sync_desktop_archive(core: &mut Core) {
    if core.workbuddy_accounts.switching {
        return;
    }
    let Some(stamp) = super::standalone::identity_stamp() else { return };
    if core.workbuddy_accounts.archived_desktop_stamp.as_ref() == Some(&stamp) {
        return;
    }
    let Some(id) = desktop_id() else { return };
    if core.workbuddy_accounts.busy.contains(&id) {
        return;
    }
    let mut rows = catalog(core);
    let Some(row) = rows.get_mut(&id).filter(|row| row.desktop_saved) else { return };
    match super::desktop_accounts::update_archive(&id, &stamp) {
        Ok(updated) => {
            if updated {
                row.desktop_lapsed = false;
                if core.store.set(CATALOG, json!(rows)).is_err() {
                    return;
                }
                emit(core, "");
            }
            core.workbuddy_accounts.archived_desktop_stamp = Some(stamp);
        }
        Err(_) => {}
    }
}

pub(crate) fn browser_owns_desktop(core: &Core) -> bool {
    let rows = catalog(core);
    !rows.is_empty()
        && desktop_id()
            .and_then(|id| rows.get(&id))
            .is_some_and(|row| row.browser_authorized)
}

pub(crate) fn remember_desktop(core: &mut Core, expected: Option<&str>, account: &Value) {
    let Some(id) = expected else { return };
    if desktop_id().as_deref() != Some(id) || account["status"] != "ready" {
        return;
    }
    let mut rows = catalog(core);
    let Some(row) = rows.get_mut(id) else { return };
    if row.browser_authorized { return; }
    row.set_balance(account.clone());
    if let Err(error) = core.store.set(CATALOG, json!(rows)) {
        eprintln!("MeterNest: could not save WorkBuddy balance: {error}");
    }
}

fn can_query(row: &Account) -> bool {
    row.browser_authorized && !row.needs_login
}

pub(crate) fn refresh_authorized(core: &mut Core, active: Option<&str>, force: bool) -> bool {
    let rows = catalog(core);
    let now = now_ms();
    for (id, row) in &rows {
        if can_query(row) && (force || (Some(id.as_str()) == active
            && core.workbuddy_accounts.next.get(id).copied().unwrap_or(0) <= now)) {
            let _ = start_query(core, id.clone(), false, false);
        }
    }
    active.and_then(|id| rows.get(id)).is_some_and(can_query)
}

fn independent(data: &Value) -> bool {
    data["independent"] == true || data["error"].as_str() == super::message("UNSUPPORTED_RUNTIME")
}

pub(crate) fn apply_fallback(core: &Core, data: &mut Value) {
    if core.workbuddy_accounts.switching {
        return;
    }
    let Some(id) = desktop_id() else { return };
    let Some(row) = catalog(core).remove(&id) else { return };
    if independent(data) {
        let busy = core.workbuddy_accounts.busy.contains(&id);
        render_balance(data, row, busy);
    } else if row.name_at > 0 && data["account"]["status"] == "ready" {
        data["account"]["identity"] = json!(row.name);
    }
}

fn render_balance(data: &mut Value, row: Account, busy: bool) {
    if !can_query(&row) {
        data["error"] = json!("请在设置 → 账号管理 → WorkBuddy 中点击「⋯ → 重新登录」完成授权。");
        if row.at > 0 && row.balance["status"] == "ready" {
            data["account"] = row.balance;
            data["updatedAt"] = json!(crate::util::to_iso(row.at));
            data["error"] = json!("显示上次读取的积分。");
        }
        return;
    }
    data["loading"] = json!(busy || data["loading"] == true);
    if row.at > 0 && row.balance["status"] == "ready" {
        data["account"] = row.balance;
        data["updatedAt"] = json!(crate::util::to_iso(row.at));
        data["error"] = json!(row.error);
    } else {
        data["error"] = if busy { json!("") } else { json!(row.error) };
    }
}

fn panel_action(lapsed: bool, conflict: bool, saved: bool) -> &'static str {
    if lapsed { "relogin" } else if conflict { "resolve" } else if saved { "switch" } else { "import" }
}

pub(crate) fn panel_switch(core: &mut Core, id: &str, action: &str) -> Result<Value, AppError> {
    let rows = catalog(core);
    let row = rows.get(id).ok_or_else(|| AppError::message("未找到 WorkBuddy 账号。"))?;
    let (configured, conflict) = super::desktop_accounts::login_state();
    if core.workbuddy_accounts.switching || core.workbuddy_accounts.login.is_some()
        || (!conflict && configured.as_deref() == Some(id))
        || action != panel_action(row.desktop_lapsed, conflict, row.desktop_saved)
    {
        return Err(AppError::message("客户端状态已变化，请重新确认切换。"));
    }
    let op = if action == "switch" { "switch-client" } else { "open-client" };
    command(core, &json!({"action":op, "id":id}))?;
    Ok(Value::Null)
}

fn switch_result(core: &Core, id: &str, error: Option<&str>) {
    if let Some(panel) = core.app.get_webview_window("panel") {
        let rows = previews(core);
        let _ = panel.emit("workbuddy-previews", rows.clone());
        let confirmed = rows.as_array().is_some_and(|items| items.iter().any(|r| r["id"] == id && r["active"] == true));
        let _ = panel.emit("workbuddy-switch-result", json!({"id":id,"confirmed":confirmed,"error":error}));
    }
}

pub(crate) fn previews(core: &Core) -> Value {
    let rows = catalog(core);
    if rows.is_empty() {
        return json!([]);
    }
    let (configured, conflict) = super::desktop_accounts::login_state();
    let active = configured.filter(|_| !conflict);
    Value::Array(rows.into_iter().map(|(id, row)| {
        let mut account = row.balance;
        if !account.is_object() {
            account = json!({});
        }
        account["identity"] = json!(row.name);
        let updated = (row.at > 0).then(|| crate::util::to_iso(row.at));
        json!({"switchAction":panel_action(row.desktop_lapsed, conflict, row.desktop_saved), "active":active.as_ref() == Some(&id), "id":id, "name":row.name, "preview":{"account":account,"updatedAt":updated,"error":row.error}})
    }).collect())
}

pub(crate) fn snapshot(core: &Core) -> Value {
    let (configured, conflict) = super::desktop_accounts::login_state();
    let desktop = configured.as_ref().filter(|_| !conflict);
    let accounts = catalog(core);
    let today = beijing_day(now_ms());
    let detected = desktop
        .filter(|id| {
            !accounts
                .get(*id)
                .is_some_and(|row| row.desktop_saved && !row.desktop_lapsed)
        })
        .map(|id| {
            let quota = &core.monitor.state["workbuddy"]["account"];
            json!({"id":id, "name":quota["identity"].as_str().unwrap_or("WorkBuddy"),
                "active":true,"balance":quota["balance"],"breakdown":quota["breakdown"],"plan":quota["plan"],
                "busy":core.workbuddy_accounts.busy.contains(id)})
        });
    let rows: Vec<_> = accounts.into_iter().map(|(id, row)| {
        let active = desktop == Some(&id);
        let balance = if desktop == Some(&id) && !row.browser_authorized && core.monitor.state["workbuddy"]["account"]["status"] == "ready" {
            &core.monitor.state["workbuddy"]["account"]
        } else { &row.balance };
        json!({"id":id,"name":row.name,"active":active,
            "balance":balance["balance"],"breakdown":balance["breakdown"],"plan":balance["plan"],"at":row.at,"error":row.error,
            "needsLogin":!can_query(&row),"desktopNeedsLogin":row.desktop_lapsed,
            "notify":row.notify,"daily":row.daily,"desktopSaved":row.desktop_saved,
            "desktopOnly":!row.browser_authorized,"busy":core.workbuddy_accounts.busy.contains(&id),
            "checkin":if row.day==today {row.checkin} else {Value::Null}})
    }).collect();
    json!({"desktopConflict":conflict,"switching":core.workbuddy_accounts.switching,"accounts":rows,"detected":detected,"authorizing":core.workbuddy_accounts.login.is_some(),
        "url":core.workbuddy_accounts.login.as_ref().and_then(|login| login.url.as_deref()),
        "saving":core.workbuddy_accounts.login.as_ref().is_some_and(|login| login.saving)})
}

fn emit(core: &Core, message: &str) {
    for window in crate::windows::settings_windows(core) {
        let mut state = snapshot(core);
        state["message"] = json!(message);
        let _ = window.emit("meternest-workbuddy-accounts", state);
    }
}

pub(crate) fn cancel(core: &mut Core) {
    if core
        .workbuddy_accounts
        .login
        .as_ref()
        .is_some_and(|login| login.saving)
    {
        return;
    }
    if let Some(login) = core.workbuddy_accounts.login.take() {
        let _ = login.cancel.send(true);
    }
}

fn login_failed(core: &mut Core, error: AppError) {
    core.workbuddy_accounts.login = None;
    emit(core, &error.message);
}

pub(crate) fn command(core: &mut Core, args: &Value) -> Result<Value, AppError> {
    let id = args["id"].as_str().unwrap_or("");
    if matches!(args["action"].as_str(), Some("list" | "switch-client")) {
        sync_desktop_name(core);
        sync_desktop_archive(core);
    }
    let mut accounts = catalog(core);
    let row_exists = accounts.contains_key(id);
    match args["action"].as_str() {
        Some("list") => {}
        Some("add" | "relogin") => {
            if core.workbuddy_accounts.login.is_some() {
                return Err(AppError::message("WorkBuddy 正在授权，请先取消当前操作。"));
            }
            if !id.is_empty() && !row_exists {
                return Err(AppError::message("未找到 WorkBuddy 账号。"));
            }
            let (cancel, receiver) = watch::channel(false);
            core.workbuddy_accounts.login = Some(Login {
                cancel,
                url: None,
                replacing: row_exists.then(|| id.to_owned()),
                saving: false,
            });
            let handle = core.handle.clone();
            core.handle.spawn_task(async move {
                let result = browser::begin().await;
                handle.post_job(Box::new(move |core| {
                    if *receiver.borrow() || core.workbuddy_accounts.login.is_none() {
                        return;
                    }
                    match result {
                        Ok((state, url)) => {
                            core.workbuddy_accounts.login.as_mut().unwrap().url = Some(url.clone());
                            crate::macos::open_url(&url);
                            emit(core, "");
                            let handle = core.handle.clone();
                            core.handle.spawn_task(async move {
                                let result = browser::poll(&state, receiver.clone()).await;
                                handle.post_job(Box::new(move |core| {
                                    if !*receiver.borrow() {
                                        finish_login(core, result);
                                    }
                                }));
                            });
                        }
                        Err(error) => login_failed(core, error),
                    }
                }));
            });
        }
        Some("cancel") => {
            cancel(core);
            emit(core, "已取消 WorkBuddy 登录。");
        }
        Some("reopen") => {
            let url = core
                .workbuddy_accounts
                .login
                .as_ref()
                .and_then(|login| login.url.as_deref())
                .ok_or_else(|| AppError::message("WorkBuddy 授权链接尚未生成。"))?;
            if !crate::macos::open_url(url) {
                return Err(AppError::message("无法打开浏览器。"));
            }
        }
        Some("import") => {
            if core.workbuddy_accounts.busy.contains(id) {
                return Err(AppError::message("WorkBuddy 正在处理此账号，请稍后重试。"));
            }
            let id = id.to_owned();
            let name = core.monitor.state["workbuddy"]["account"]["identity"]
                .as_str()
                .unwrap_or("WorkBuddy")
                .to_owned();
            core.workbuddy_accounts.busy.insert(id.clone());
            let handle = core.handle.clone();
            core.handle.spawn_task(async move {
                let key = id.clone();
                let saved =
                    tokio::task::spawn_blocking(move || super::desktop_accounts::archive(&key))
                        .await
                        .map_err(|_| super::failure("NETWORK_ERROR"))
                        .and_then(|result| result);
                // Desktop login and independent browser authorization are separate.
                let authorized = saved.is_ok() && read_session(id.clone()).await
                    .is_ok_and(|session| browser::account_id(&session.uid, &session.workspace) == id);
                handle.post_job(Box::new(move |core| {
                    core.workbuddy_accounts.busy.remove(&id);
                    let saved = saved.and_then(|()| {
                        let mut rows = catalog(core);
                        let row = rows.entry(id.clone()).or_default();
                        if row.name.is_empty() {
                            row.name = name;
                        }
                        row.desktop_saved = true;
                        row.desktop_lapsed = false;
                        core.store.set(
                            CATALOG,
                            serde_json::to_value(rows).map_err(serialization_error)?,
                        )?;
                        sync_desktop_name(core);
                        if authorized {
                            register(core, &id, None)?;
                            start_query(core, id, false, false)?;
                        }
                        Ok::<(), AppError>(())
                    });
                    emit(
                        core,
                        saved
                            .err()
                            .as_ref()
                            .map_or("账号已导入", |err| &err.message),
                    );
                }));
            });
        }
        Some("switch-client") if accounts.get(id).is_some_and(|row| row.desktop_saved) => {
            if !core.workbuddy_accounts.busy.is_empty()
                || core.scheduler.busy.get("workbuddy") == Some(&true)
            {
                return Err(AppError::message("WorkBuddy 正在执行任务，请稍后再切换。"));
            }
            let id = id.to_owned();
            let previous = desktop_id();
            core.workbuddy_accounts.switching = true;
            core.monitor.invalidate_workbuddy_session();
            let app = core.app.clone();
            core.workbuddy_accounts.busy.insert(id.clone());
            let handle = core.handle.clone();
            core.handle.spawn_task(async move {
                let result = super::desktop_accounts::switch(app, &id).await;
                handle.post_job(Box::new(move |core| {
                    core.workbuddy_accounts.switching = false;
                    core.workbuddy_accounts.busy.remove(&id);
                    match result {
                        Ok(()) => {
                            let mut rows = catalog(core);
                            if let Some(row) = rows.get_mut(&id) {
                                row.desktop_lapsed = false;
                            }
                            let mut prefs = core.prefs();
                            if let Some(previous) = previous.filter(|old| old != &id) {
                                let row = rows.entry(previous).or_default();
                                row.desktop_saved = true;
                                if !row.browser_authorized {
                                    row.daily = prefs["automation"]["workbuddy"]["daily"] == true;
                                    row.notify = prefs["automation"]["workbuddy"]["notify"] == true;
                                }
                                if row.name.is_empty() {
                                    row.name = "WorkBuddy".into();
                                }
                            }
                            let (daily, notify) = rows
                                .get(&id)
                                .filter(|row| !row.browser_authorized)
                                .map_or((false, false), |row| (row.daily, row.notify));
                            prefs["automation"]["workbuddy"] =
                                json!({"daily":daily,"notify":notify});
                            let saved = serde_json::to_value(rows)
                                .map_err(serialization_error)
                                .and_then(|rows| {
                                    core.store
                                        .set_all([(CATALOG, rows), ("preferences", prefs)])
                                });
                            if saved.is_ok() {
                                crate::automations::scheduler::update_settings(core);
                            }
                            sync_desktop_name(core);
                            crate::monitor::refresh_workbuddy(core, true);
                            switch_result(core, &id, saved.as_ref().err().map(|e| e.message.as_str()));
                            emit(
                                core,
                                saved.err().as_ref().map_or(
                                    "账号已切换，可以打开 WorkBuddy。",
                                    |err| &err.message,
                                ),
                            );
                        }
                        Err(error) => {
                            if error.code == "DESKTOP_LOGIN_UNAVAILABLE" {
                                let mut rows = catalog(core);
                                if let Some(row) = rows.get_mut(&id) {
                                    row.desktop_lapsed = true;
                                }
                                if let Ok(value) = serde_json::to_value(rows) {
                                    let _ = core.store.set(CATALOG, value);
                                }
                            }
                            crate::monitor::refresh_workbuddy(core, true);
                            switch_result(core, &id, Some(&error.message));
                            emit(core, &error.message);
                        }
                    }
                }));
            });
        }
        Some("open-client") => {
            crate::client_proxy::launch_workbuddy(core)?;
        }
        Some("remove") if row_exists => {
            let (desktop, conflict) = super::desktop_accounts::status();
            if conflict { return Err(AppError::message("请先在 WorkBuddy 中确认当前账号。")); }
            if desktop.as_deref() == Some(id) {
                return Err(AppError::message(
                    "请先切换到其他账号，再移除当前登录账号。",
                ));
            }
            if core.workbuddy_accounts.login.is_some()
                || core.workbuddy_accounts.switching
                || !core.workbuddy_accounts.busy.insert(id.to_owned())
            {
                return Err(AppError::message("WorkBuddy 正在处理此账号，请稍后重试。"));
            }
            let id = id.to_owned();
            let handle = core.handle.clone();
            core.handle.spawn_task(async move {
                let key = id.clone();
                let result = tokio::task::spawn_blocking(move || {
                    super::desktop_accounts::forget(&key)?;
                    crate::vault::remove(SERVICE, &key)
                })
                .await
                .map_err(|_| super::failure("NETWORK_ERROR"))
                .and_then(|result| result);
                handle.post_job(Box::new(move |core| {
                    core.workbuddy_accounts.busy.remove(&id);
                    let result = result.and_then(|()| {
                        let mut rows = catalog(core);
                        rows.remove(&id);
                        core.store.set(
                            CATALOG,
                            serde_json::to_value(rows).map_err(serialization_error)?,
                        )?;
                        core.workbuddy_accounts.next.remove(&id);
                        Ok(())
                    });
                    emit(
                        core,
                        result
                            .err()
                            .as_ref()
                            .map_or("账号已移除", |error| &error.message),
                    );
                }));
            });
        }
        Some("save") if row_exists => {
            let row = accounts.get_mut(id).unwrap();
            for (field, value) in args["value"]
                .as_object()
                .ok_or_else(|| AppError::message("WorkBuddy 设置无效。"))?
            {
                match (field.as_str(), value.as_bool()) {
                    ("daily", Some(value)) => row.daily = value,
                    ("notify", Some(value)) => row.notify = value,
                    _ => return Err(AppError::message("WorkBuddy 设置无效。")),
                }
            }
            core.store.set(
                CATALOG,
                serde_json::to_value(accounts).map_err(serialization_error)?,
            )?;
        }
        Some("run") if row_exists => {
            start_query(core, id.to_owned(), true, true)?;
        }
        _ => return Err(AppError::message("无效的 WorkBuddy 账号操作。")),
    }
    Ok(snapshot(core))
}

fn finish_login(core: &mut Core, result: Result<(Session, String), AppError>) {
    let Some(login) = core.workbuddy_accounts.login.as_ref() else {
        return;
    };
    let (session, name) = match result {
        Ok(result) => result,
        Err(error) => {
            login_failed(core, error);
            return;
        }
    };
    let id = browser::account_id(&session.uid, &session.workspace);
    if login
        .replacing
        .as_ref()
        .is_some_and(|expected| expected != &id)
    {
        login_failed(
            core,
            AppError::message("授权的 WorkBuddy 账号或工作区与所选账号不一致。"),
        );
        return;
    }
    if core.workbuddy_accounts.busy.contains(&id) {
        login_failed(
            core,
            AppError::message("WorkBuddy 账号正在刷新，请稍后重新授权。"),
        );
        return;
    }
    core.workbuddy_accounts.login.as_mut().unwrap().saving = true;
    core.workbuddy_accounts.busy.insert(id.clone());
    emit(core, "");
    let handle = core.handle.clone();
    core.handle.spawn_task(async move {
        let saved = save_session(id.clone(), &session).await;
        handle.post_job(Box::new(move |core| {
            core.workbuddy_accounts.busy.remove(&id);
            core.workbuddy_accounts.login = None;
            let saved = saved.and_then(|()| register(core, &id, Some(name)));
            match saved {
                Ok(()) => {
                    emit(core, "WorkBuddy 账号已授权。");
                    let _ = start_query(core, id, false, true);
                }
                Err(error) => emit(core, &error.message),
            }
        }));
    });
}

fn register(core: &mut Core, id: &str, name: Option<String>) -> Result<(), AppError> {
    let mut rows = catalog(core);
    let row = rows.entry(id.into()).or_default();
    let first = !row.browser_authorized;
    if let Some(name) = name {
        if !name.trim().is_empty() && (name != "WorkBuddy" || row.name.is_empty()) {
            row.set_name(name, now_ms());
        }
    }
    row.browser_authorized = true;
    row.needs_login = false;
    row.error.clear();
    let mut prefs = core.prefs();
    let legacy = &prefs["automation"]["workbuddy"];
    let migrate = first
        && desktop_id().as_deref() == Some(id)
        && (legacy["daily"] == true || legacy["notify"] == true);
    if migrate {
        row.daily = legacy["daily"] == true;
        row.notify = legacy["notify"] == true;
        prefs["automation"]["workbuddy"] = json!({"daily":false,"notify":false});
        core.store.set_all([
            (
                CATALOG,
                serde_json::to_value(rows).map_err(serialization_error)?,
            ),
            ("preferences", prefs),
        ])?;
        crate::automations::scheduler::update_settings(core);
    } else {
        core.store.set(
            CATALOG,
            serde_json::to_value(rows).map_err(serialization_error)?,
        )?;
    }
    Ok(())
}

fn start_query(core: &mut Core, id: String, claim: bool, manual: bool) -> Result<(), AppError> {
    if core.prefs()["enabledProviders"]["workbuddy"] != true
        || core.workbuddy_accounts.busy.contains(&id)
    {
        return Err(AppError::message("WorkBuddy 正在刷新或已暂停。"));
    }
    let mut rows = catalog(core);
    let row = rows
        .get_mut(&id)
        .ok_or_else(|| AppError::message("未找到 WorkBuddy 账号。"))?;
    if !can_query(row) {
        return Err(super::failure("AUTH_EXPIRED"));
    }
    let name = row.name.clone();
    let day = beijing_day(now_ms());
    if claim {
        if row.day == day
            && matches!(
                row.checkin["outcome"].as_str(),
                Some("done" | "claimed" | "own-app")
            )
        {
            return Ok(());
        }
        // Reserve before attempting a claim. The endpoint is checked again before a manual retry.
        row.day = day.clone();
        row.checkin = json!({"outcome":"checking"});
        core.store.set(
            CATALOG,
            serde_json::to_value(rows).map_err(serialization_error)?,
        )?;
    }
    core.workbuddy_accounts.busy.insert(id.clone());
    let minutes = core.prefs()["refreshMinutes"]["workbuddy"]
        .as_i64()
        .unwrap_or(5);
    core.workbuddy_accounts.next.insert(
        id.clone(),
        now_ms().saturating_add(minutes.saturating_mul(60_000)),
    );
    let handle = core.handle.clone();
    let details = core.monitor.show_workbuddy_history;
    core.handle.spawn_task(async move {
        let result = browser::query(id.clone(), name, claim, details).await;
        handle.post_job(Box::new(move |core| {
            core.workbuddy_accounts.busy.remove(&id);
            let mut rows = catalog(core);
            let Some(row) = rows.get_mut(&id) else { return };
            let report = claim && row.notify && core.packaged;
            match result {
                Ok((balance, checkin)) => {
                    row.set_balance(balance);
                    row.error.clear();
                    if let Some(checkin) = checkin {
                        row.checkin = checkin;
                    }
                }
                Err(error) => {
                    row.needs_login = matches!(error.code.as_str(), "AUTH_EXPIRED" | "AUTH_REQUIRED");
                    row.error = error.message;
                    if claim {
                        row.checkin = json!({"outcome":"error","message":row.error});
                    }
                }
            }
            let notification =
                report.then(|| format!("{} · {}", row.name, checkin_message(&row.checkin)));
            if let Err(error) = serde_json::to_value(rows)
                .map_err(serialization_error)
                .and_then(|value| core.store.set(CATALOG, value))
            {
                emit(core, &error.message);
                return;
            }
            if let Some(message) = notification {
                crate::macos::notifications::show(
                    &core.app,
                    if manual {
                        "WorkBuddy 手动签到"
                    } else {
                        "WorkBuddy 自动签到"
                    },
                    message,
                );
            }
            emit(core, "");
            if independent(&core.monitor.state["workbuddy"])
                && desktop_id().as_deref() == Some(&id) {
                crate::monitor::publish(core);
            }
            if let Some(panel) = core.app.get_webview_window("panel") {
                let _ = panel.emit("workbuddy-previews", previews(core));
            }
        }));
    });
    emit(core, "");
    Ok(())
}

fn checkin_message(value: &Value) -> &str {
    match value["outcome"].as_str() {
        Some("claimed") => "签到成功",
        Some("done") => "今天已经签到",
        Some("own-app") => "请在 WorkBuddy 客户端签到",
        Some("inactive" | "ineligible") => "当前没有可参加的签到活动",
        _ => "签到结果未确认",
    }
}

pub(crate) fn tick(core: &mut Core, now: i64) {
    if core.prefs()["enabledProviders"]["workbuddy"] != true
        || !core.workbuddy_accounts.busy.is_empty()
    {
        return;
    }
    let day = beijing_day(now);
    for (id, row) in catalog(core) {
        if !can_query(&row) {
            continue;
        }
        let claim = row.daily && row.day != day;
        let due = core.workbuddy_accounts.next.get(&id).copied().unwrap_or(0) <= now;
        if claim || due {
            let _ = start_query(core, id, claim, false);
            break;
        }
    }
}

#[cfg(test)]
mod independent_tests {
    use super::*;

    #[test]
    fn existing_personal_account_can_adopt_a_new_nickname() {
        let mut row: Account = serde_json::from_value(json!({"name":"Old · Alias"})).unwrap();
        assert!(row.apply_nickname(super::super::desktop_accounts::Nickname {
            name: "New".into(), enterprise: false, saved_at: 123,
        }));
        assert_eq!(row.name, "New");
        assert_eq!(row.name_at, 123);
    }

    #[test]
    fn rename_preserves_workspace_and_rejects_older_snapshots() {
        let mut row = Account {
            name: "Old · Team".into(), name_at: 10, daily: true,
            balance: json!({"identity":"Old · Team","balance":42}),
            ..Default::default()
        };
        let profile = |saved_at| super::super::desktop_accounts::Nickname {
            name: "New".into(), enterprise: true, saved_at,
        };
        assert!(!row.apply_nickname(profile(9)));
        assert_eq!(row.name, "Old · Team");
        assert!(row.apply_nickname(profile(11)));
        assert_eq!(row.name, "New · Team");
        assert_eq!(row.balance, json!({"identity":"New · Team","balance":42}));
        assert!(row.daily);
        assert!(!row.apply_nickname(profile(11)));
        row.set_balance(json!({"identity":"Old · Team","balance":43}));
        assert_eq!(row.balance, json!({"identity":"New · Team","balance":43}));
    }

    #[test]
    fn browser_accounts_without_desktop_sessions_display_their_own_balances() {
        for amount in [100, 275] {
            let row = Account {
                browser_authorized: true,
                at: 1700000000000,
                balance: json!({"status":"ready","balance":amount}),
                ..Default::default()
            };
            assert!(can_query(&row));
            let mut data = json!({"independent":true});
            render_balance(&mut data, row, false);
            assert_eq!(data["account"]["balance"], amount);
            assert_eq!(data["error"], "");
        }
    }

    #[test]
    fn expired_or_desktop_only_sessions_do_not_query_independently() {
        for authorized in [true, false] {
            let row = Account {
                browser_authorized: authorized,
                needs_login: authorized,
                desktop_saved: true,
                ..Default::default()
            };
            assert!(!can_query(&row));
            let mut data = json!({});
            render_balance(&mut data, row, false);
            assert!(data["account"].is_null());
            assert!(!data["error"].as_str().unwrap().is_empty());
        }
    }
}
