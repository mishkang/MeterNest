use super::browser::{self, Session};
use crate::core::Core;
use crate::error::AppError;
use crate::util::{beijing_day, now_ms};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use tokio::sync::watch;

const CATALOG: &str = "workBuddyAccounts";
const SERVICE: &str = "MeterNest WorkBuddy Accounts";

#[derive(Default)]
pub(crate) struct State {
    busy: HashSet<String>,
    pub(crate) switching: bool,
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
    notify: bool,
    daily: bool,
    balance: Value,
    at: i64,
    error: String,
    needs_login: bool,
    browser_authorized: bool,
    desktop_saved: bool,
    desktop_lapsed: bool,
    day: String,
    checkin: Value,
}

pub(super) async fn read_session(id: String) -> Result<Session, AppError> {
    tokio::task::spawn_blocking(move || {
        let raw = crate::codex_accounts::storage::keychain_read(SERVICE, &id)?
            .ok_or_else(|| super::failure("AUTH_EXPIRED"))?;
        serde_json::from_str(&raw).map_err(|_| super::failure("AUTH_EXPIRED"))
    })
    .await
    .map_err(|_| super::failure("NETWORK_ERROR"))?
}

pub(super) async fn save_session(id: String, session: &Session) -> Result<(), AppError> {
    let raw = serde_json::to_string(session).map_err(serialization_error)?;
    tokio::task::spawn_blocking(move || {
        crate::codex_accounts::storage::keychain_write(SERVICE, &id, &raw)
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

use super::desktop_accounts::active as desktop_id;

pub(crate) fn browser_owns_desktop(core: &Core) -> bool {
    let rows = catalog(core);
    !rows.is_empty()
        && desktop_id()
            .and_then(|id| rows.get(&id))
            .is_some_and(|row| row.browser_authorized)
}

pub(crate) fn snapshot(core: &Core) -> Value {
    let desktop = desktop_id();
    let accounts = catalog(core);
    let today = beijing_day(now_ms());
    let detected = desktop
        .as_ref()
        .filter(|id| {
            !accounts
                .get(*id)
                .is_some_and(|row| row.desktop_saved && !row.desktop_lapsed)
        })
        .map(|id| {
            let quota = &core.monitor.state["workbuddy"]["account"];
            json!({"id":id, "name":quota["identity"].as_str().unwrap_or("WorkBuddy"),
                "active":true,"balance":quota["balance"],"plan":quota["plan"],
                "busy":core.workbuddy_accounts.busy.contains(id)})
        });
    let rows: Vec<_> = accounts.into_iter().map(|(id, row)| {
        let active = desktop.as_ref() == Some(&id);
        let balance = if active && !row.browser_authorized {
            &core.monitor.state["workbuddy"]["account"]
        } else { &row.balance };
        json!({"id":id,"name":row.name,"active":active,
            "balance":balance["balance"],"plan":balance["plan"],"at":row.at,"error":row.error,
            "needsLogin":row.needs_login || row.desktop_lapsed,"browserNeedsLogin":row.needs_login,
            "notify":row.notify,"daily":row.daily,"desktopSaved":row.desktop_saved && !row.desktop_lapsed,
            "desktopOnly":!row.browser_authorized,"busy":core.workbuddy_accounts.busy.contains(&id),
            "checkin":if row.day==today {row.checkin} else {Value::Null}})
    }).collect();
    json!({"accounts":rows,"detected":detected,"authorizing":core.workbuddy_accounts.login.is_some(),
        "url":core.workbuddy_accounts.login.as_ref().and_then(|login| login.url.as_deref()),
        "saving":core.workbuddy_accounts.login.as_ref().is_some_and(|login| login.saving)})
}

fn emit(core: &Core, message: &str) {
    if let Some(window) = core.app.get_webview_window("settings") {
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
                handle.post_job(Box::new(move |core| {
                    core.workbuddy_accounts.busy.remove(&id);
                    let saved = saved.and_then(|()| {
                        let mut rows = catalog(core);
                        let row = rows.entry(id).or_default();
                        if row.name.is_empty() {
                            row.name = name;
                        }
                        row.desktop_saved = true;
                        row.desktop_lapsed = false;
                        core.store.set(
                            CATALOG,
                            serde_json::to_value(rows).map_err(serialization_error)?,
                        )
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
                            crate::monitor::refresh_workbuddy(core, true);
                            emit(
                                core,
                                saved.err().as_ref().map_or(
                                    "客户端账号已切换，可以打开 WorkBuddy。",
                                    |err| &err.message,
                                ),
                            );
                        }
                        Err(error) => {
                            if error.code == "AUTH_EXPIRED"
                                || (error.code == "AUTH_REQUIRED" && previous.is_some())
                            {
                                let mut rows = catalog(core);
                                if let Some(row) = rows.get_mut(&id) {
                                    row.desktop_lapsed = true;
                                }
                                if let Ok(value) = serde_json::to_value(rows) {
                                    let _ = core.store.set(CATALOG, value);
                                }
                            }
                            crate::monitor::refresh_workbuddy(core, true);
                            emit(core, &error.message);
                        }
                    }
                }));
            });
        }
        Some("open-client") => {
            let application = std::process::Command::new("/usr/bin/open")
                .args(["-a", "WorkBuddy"])
                .status()?;
            if !application.success() {
                return Err(AppError::message("未找到 WorkBuddy 客户端。"));
            }
        }
        Some("remove") if row_exists => {
            if desktop_id().as_deref() == Some(id) {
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
                    crate::codex_accounts::storage::keychain_remove(SERVICE, &key)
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
            let saved = saved.and_then(|()| register(core, &id, name));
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

fn register(core: &mut Core, id: &str, name: String) -> Result<(), AppError> {
    let mut rows = catalog(core);
    let row = rows.entry(id.into()).or_default();
    let first = !row.browser_authorized;
    row.name = name;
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
    if row.needs_login || !row.browser_authorized {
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
    core.handle.spawn_task(async move {
        let result = browser::query(id.clone(), name, claim, false).await;
        handle.post_job(Box::new(move |core| {
            core.workbuddy_accounts.busy.remove(&id);
            let mut rows = catalog(core);
            let Some(row) = rows.get_mut(&id) else { return };
            let report = claim && row.notify && core.packaged;
            match result {
                Ok((balance, checkin)) => {
                    row.at = now_ms();
                    row.balance = balance;
                    row.error.clear();
                    if let Some(checkin) = checkin {
                        row.checkin = checkin;
                    }
                }
                Err(error) => {
                    row.needs_login = error.code == "AUTH_EXPIRED";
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
        if row.needs_login || !row.browser_authorized {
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
