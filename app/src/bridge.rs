use crate::core::CoreHandle;
use crate::error::AppError;
use crate::monitor;
use serde_json::{json, Value};
use crate::desktop::WebviewWindow;

type Reply = std::sync::mpsc::Sender<Result<Value, AppError>>;

fn call(
    state: CoreHandle,
    window: &str,
    allowed: &[&str],
    job: impl FnOnce(&mut crate::core::Core, Reply) + Send + 'static,
) -> Result<Value, AppError> {
    if !allowed.contains(&window) {
        return Err(AppError::message("拒绝非授权窗口的请求"));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let window = window.to_string();
    state.post_job(Box::new(move |core| {
        if core.app.get_webview_window(&window).is_none() {
            let _ = tx.send(Err(AppError::message(format!("拒绝非{}窗口的请求", window))));
            return;
        }
        job(core, tx);
    }));
    rx.recv().map_err(|_| AppError::message("应用已退出"))?
}

pub fn codex_monitor_read(window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["panel"], move |core, tx| {
        let _ = tx.send(Ok(monitor::snapshot(core)));
    })
}

pub fn codex_monitor_select(provider: String, window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["panel"], move |core, tx| {
        let _ = tx.send(monitor::select_provider(core, &provider, false));
    })
}

pub fn codex_monitor_refresh(provider: String, window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["panel"], move |core, tx| {
        let _ = tx.send(Ok(monitor::refresh(core, &provider)));
    })
}

pub fn codex_monitor_fit(provider: String, height: f64, window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<bool, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["panel"], move |core, tx| {
        let _ = tx.send(monitor::fit_panel_height(core, &provider, height).map(|value| json!(value)));
    })
    .map(|_| true)
}

pub fn codex_monitor_hide(window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<bool, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["panel"], move |core, tx| {
        monitor::hide_panel(core);
        let _ = tx.send(Ok(json!(true)));
    })
    .map(|_| true)
}

pub fn codex_monitor_open(url: String, window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<bool, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["panel"], move |core, tx| {
        // Only feed home pages and normalized record or message links may be opened.
        let feed_enabled = {
            let prefs = core.prefs();
            prefs.get("showResetFeed").and_then(Value::as_bool).unwrap_or(true)
                && core.monitor.enabled_providers.get("codex").and_then(Value::as_bool).unwrap_or(false)
        };
        let mut allowed: Vec<String> = Vec::new();
        if feed_enabled {
            for source in crate::monitor::data::SOURCES.iter() {
                allowed.push(source.home.to_string());
            }
            for record in core.monitor.state.get("records").and_then(Value::as_array).cloned().unwrap_or_default() {
                if let Some(link) = record.get("link").and_then(Value::as_str) {
                    if !link.is_empty() {
                        allowed.push(link.to_string());
                    }
                }
                if let Some(posts) = record.get("posts").and_then(Value::as_array) {
                    allowed.extend(posts.iter().filter_map(|post| post["url"].as_str()).map(str::to_owned));
                }
            }
        }
        if !allowed.contains(&url) {
            let _ = tx.send(Err(AppError::message("不允许打开此地址")));
            return;
        }
        let opened = crate::macos::open_url(&url);
        let _ = tx.send(if opened { Ok(json!(true)) } else { Err(AppError::message("不允许打开此地址")) });
    })
    .map(|_| true)
}

pub fn meternest_hover_ready(window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<bool, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["hover"], move |core, tx| {
        crate::monitor::hover::on_page_ready(core);
        let _ = tx.send(Ok(json!(true)));
    })
    .map(|_| true)
}

pub fn meternest_hover_fit(width: f64, height: f64, window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<bool, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["hover"], move |core, tx| {
        let ok = crate::monitor::hover::fit(core, width, height);
        let _ = tx.send(Ok(json!(ok)));
    })
    .map(|_| true)
}

fn settings_snapshot(core: &mut crate::core::Core) -> Value {
    let prefs = core.prefs();
    let mut value = prefs.clone();
    value["locale"] = crate::i18n::payload(crate::i18n::resolve(&prefs));
    value["version"] = json!(env!("CARGO_PKG_VERSION"));
    value["initialPage"] = json!("general");
    value["startupSupported"] = json!(core.packaged);
    {
    value["wakeState"] = crate::automations::system_wake::snapshot(core);
    value["automationState"] = crate::automations::scheduler::snapshot(core);
    }
    value
}

fn save_settings(core: &mut crate::core::Core, patch: &Value) -> Result<Value, AppError> {
    let previous = core.prefs();
    let mut validated = crate::prefs::patch_settings(&previous, patch).map_err(AppError::message)?;
    validated["automation"]["codex"] = previous["automation"]["codex"].clone();
    if validated == previous {
        return Ok(settings_snapshot(core));
    }
    let previous_proxy = core.proxy_url();
    let open_at_login = validated["openAtLogin"].as_bool().unwrap_or(false);
    let previous_login = previous["openAtLogin"].as_bool().unwrap_or(false);
    let startup = (open_at_login != previous_login).then(|| crate::login_startup::LoginStartup::new(core.packaged));
    if let Some(startup) = &startup {
        startup.set_enabled(open_at_login).map_err(AppError::message)?;
    }
    if let Err(error) = core.store.set("preferences", validated) {
        let message = if let Some(Err(rollback)) = startup.map(|startup| startup.set_enabled(previous_login)) {
            format!("{}。登录启动设置未能恢复：{}", error.message, rollback)
        } else {
            error.message
        };
        return Err(AppError::message(message));
    }
    if patch.get("keepDisplayOnLock").is_some() {
        let enabled = core.prefs()["keepDisplayOnLock"] == true;
        crate::macos::lock_display::configure(core, enabled);
        if patch.as_object().is_some_and(|fields| fields.len() == 1) {
            return Ok(settings_snapshot(core));
        }
    }
    if previous["theme"] != core.prefs()["theme"] {
        if let Some(panel) = core.app.get_webview_window("panel") {
            let _ = panel.emit("codex-monitor-updated", monitor::snapshot(core));
        }
        if patch.as_object().is_some_and(|fields| fields.len() == 1 && fields.contains_key("theme")) {
            return Ok(settings_snapshot(core));
        }
    }
    if previous["language"] != core.prefs()["language"] {
        crate::i18n::apply(core);
    }
    monitor::update_refresh_settings(core);
    monitor::update_network_settings(core, &previous_proxy);
    if previous_proxy != core.proxy_url() { crate::client_proxy::reset(core); }
    monitor::update_provider_settings(core);
    monitor::update_tray_title(core);
    crate::automations::scheduler::update_settings(core);
    crate::automations::system_wake::sync(core);
    Ok(settings_snapshot(core))
}

pub async fn meternest_notification_authorize(window: crate::desktop::WebviewWindow) -> Result<bool, AppError> {
    if !matches!(window.label(), "panel") {
        return Err(AppError::message("无权执行此操作"));
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    crate::macos::notifications::request_authorization(window.app_handle(), move |granted| {
        let _ = sender.send(granted);
    }).map_err(|_| AppError::message("无法请求系统通知权限"))?;
    receiver.await.map_err(|_| AppError::message("无法获取系统通知权限"))
}

pub fn meternest_wake_manage(action: String, window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    let window_label = window.label().to_string();
    if !matches!(window_label.as_str(), "panel") {
        return Err(AppError::message("拒绝非授权窗口的请求"));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    state.post_job(Box::new(move |core| {
        if core.app.get_webview_window(&window_label).is_none() {
            let _ = tx.send(Err(AppError::message(format!("拒绝非{}窗口的请求", window_label))));
            return;
        }
        let context = match crate::automations::system_wake::prepare_manage(core, &action) {
            Ok(context) => context,
            Err(message) => {
                let _ = tx.send(Err(AppError::message(message)));
                return;
            }
        };
        let handle = core.handle.clone();
        std::thread::spawn(move || {
            let result = crate::automations::system_wake::execute_manage(context);
            handle.post_job(Box::new(move |core| {
                let reply = crate::automations::system_wake::finish_manage(core, result);
                if action == "uninstall" && reply.is_ok() {
                    // Uninstalling the component also clears the wake preference.
                    if let Err(error) = crate::automations::scheduler::accounts::clear_wake(core) {
                        let _ = tx.send(Err(error));
                        return;
                    }

                }
                let _ = tx.send(reply.map_err(AppError::message));
            }));
        });
    }));
    rx.recv().map_err(|_| AppError::message("应用已退出"))?
}

pub fn meternest_automation_state(window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["panel"], move |core, tx| {
        crate::automations::scheduler::restore_workbuddy_state(core, true);
        let mut value = crate::automations::scheduler::snapshot(core);
        value["wake"] = crate::automations::system_wake::snapshot(core);
        let _ = tx.send(Ok(value));
    })
}

pub fn meternest_automation_run(source: String, window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    if source != "codex" && source != "workbuddy" {
        return Err(AppError::message("无效的任务来源"));
    }
    let window_label = window.label().to_string();
    call(state, &window_label, &["panel"], move |core, tx| {
        let value = crate::automations::scheduler::run(core, &source);
        let _ = tx.send(Ok(value));
    })
}

// Keep the original settings request open while per-account events update rows.
// Only check local task state here. Never issue another quota or subscription request.
fn finish_list_refresh(core: &mut crate::core::Core, tx: Reply, mut catalog: Value,
    started: std::time::Instant, sampled_since: i64) {
    let pending = monitor::codex_quota::list_pending(core)
        || crate::automations::scheduler::accounts::list_pending(core);
    if pending && started.elapsed().as_secs() < 120 && !core.monitor.disposed {
        core.handle.post_after(150, Box::new(move |core| {
            finish_list_refresh(core, tx, catalog, started, sampled_since);
        }));
        return;
    }
    crate::codex_accounts::quota::attach(&core.store, &mut catalog);
    catalog["refreshTimedOut"] = json!(pending);
    let stale: Vec<_> = catalog["accounts"].as_array().into_iter().flatten()
        .filter(|row| row["needsLogin"] != true && row["quota"]["sampledAt"].as_i64().unwrap_or(0) < sampled_since)
        .filter_map(|row| row["email"].as_str())
        .collect();
    catalog["staleAccounts"] = json!(stale);
    let _ = tx.send(Ok(catalog));
}

fn codex_accounts(window: WebviewWindow, state: CoreHandle, operation: crate::codex_accounts::Operation, refresh_all: bool) -> Result<Value, AppError> {
    let label = window.label().to_owned();
    call(state, &label, &["panel"], move |core, tx| {
        if refresh_all && core.codex_login_cancel.is_some() {
            let _ = tx.send(Err(AppError::message("请先完成或取消浏览器授权。")));
            return;
        }
        if refresh_all && (!core.monitor.network || core.monitor.disposed || core.codex_switching
            || !monitor::enabled(core, "codex")) {
            let _ = tx.send(Err(AppError::message("暂时无法刷新，请检查网络和 Codex 显示设置。")));
            return;
        }
        let sampled_since = crate::util::now_ms();
        let changes_native = operation.changes_native();
        let browser_login = operation.browser_login();
        let login_visible = || core.monitor.panel_visible && core.monitor.inline_settings;
        if browser_login && (core.codex_login_cancel.is_some() || !login_visible()) {
            let _ = tx.send(Err(AppError::message("账号操作进行中，请稍候。")));
            return;
        }
        let reading = matches!(operation, crate::codex_accounts::Operation::List);
        let removed = if let crate::codex_accounts::Operation::Remove(id) = &operation {
            Some(id.clone())
        } else {
            None
        };
        if changes_native && (core.client_proxy.busy || core.codex_switching || core.scheduler.busy.get("codex") == Some(&true)) {
            let _ = tx.send(Err(AppError::message("Codex 正在执行任务，请稍后再切换账号。")));
            return;
        }
        let plan = if let crate::codex_accounts::Operation::Switch(_, pid) = &operation {
            match crate::client_proxy::SwitchPlan::new(core, *pid) {
                Ok(plan) => Some(plan),
                Err(error) => { let _ = tx.send(Err(error)); return; }
            }
        } else { None };
        let cancel = browser_login.then(|| {
            let (sender, receiver) = tokio::sync::watch::channel(false);
            core.codex_login_cancel = Some(sender);
            (receiver, core.handle.clone())
        });
        let path = core.store.codex_accounts_path();
        let proxy = core.proxy_url();
        if changes_native {
            core.codex_switching = true;
        }
        let handle = core.handle.clone();
        handle.clone().spawn_task(async move {
            let (result, changed, sync_id) = crate::codex_accounts::run(plan.as_ref(), path, proxy, operation, cancel).await;
            handle.post_job(Box::new(move |core| {
                if browser_login {
                    core.codex_login_cancel = None;
                    core.codex_login_url = None;
                }
                if changes_native {
                    core.codex_switching = false;
                    if changed {
                        let active = result.as_ref().ok().and_then(|value| value["accounts"].as_array())
                            .and_then(|rows| rows.iter().find(|row| row["active"] == true))
                            .and_then(|row| row["id"].as_str());
                        crate::automations::scheduler::on_native_login_change(core, active);
                    }
                    monitor::codex_login_change_finished(core, changed);
                    crate::automations::scheduler::arm(core);
                }
                let result = result.and_then(|mut value| {
                    if let Some(id) = removed {
                        crate::codex_accounts::quota::forget(&mut core.store, &id);
                        crate::codex_accounts::subscription::forget(core, &id);
                        crate::automations::scheduler::accounts::forget(core, &id);
                    }
                    if let Some((id, added)) = sync_id {
                        if added {
                            crate::automations::scheduler::accounts::initialize_new(core, &id)?;
                        }
                        crate::codex_accounts::subscription::refresh(core, Some(&id), "", true);
                    } else if reading && !refresh_all {
                        crate::codex_accounts::subscription::refresh(core, None, "", refresh_all);
                    }
                    crate::codex_accounts::quota::attach(&core.store, &mut value);
                    Ok(value)
                });
                let read_quota = reading && result.is_ok();
                let result = match result {
                    Err(error) if error.code == "CODEX_LOGIN_CANCELLED" => Ok(json!({"cancelled":true})),
                    result => result,
                };
                if refresh_all {
                    if let Ok(catalog) = result {
                        crate::automations::scheduler::accounts::refresh_saved(core, &catalog);
                        finish_list_refresh(core, tx, catalog, std::time::Instant::now(), sampled_since);
                        return;
                    }
                }
                if let Some(plan) = plan.filter(|_| changed) {
                    plan.resume(core, Box::new(move |started| {
                        let _ = tx.send(result.map(|mut catalog| {
                            catalog["launchFailed"] = json!(!started);
                            catalog
                        }));
                    }));
                    return;
                }
                let _ = tx.send(result);
                if read_quota {
                    monitor::refresh_provider(core, "codex", false);
                }
            }));
        });
    })
}

fn account_automation(core: &mut crate::core::Core, args: &Value) -> Result<Value, AppError> {
    use crate::automations::scheduler::accounts;
    let id = args["id"].as_str().ok_or_else(|| AppError::message("无效的账号操作。"))?;
    let catalog = crate::codex_accounts::saved_accounts(core.store.codex_accounts_path())?;
    let row = catalog.as_array().into_iter().flatten().find(|row| row["id"] == id)
        .ok_or_else(|| AppError::message("本机 Codex 登录已变化，请重新检测后再切换。"))?;
    match args["action"].as_str() {
        Some("read") => {}
        Some("save") => {
            let mut config = accounts::preferences(core, id);
            let patch = args["value"].as_object().ok_or_else(|| AppError::message("无效的账号操作。"))?;
            for (field, value) in patch {
                if !matches!(field.as_str(), "notify" | "wake" | "onReset" | "daily" | "times") {
                    return Err(AppError::message("无效的账号操作。"));
                }
                config[field] = value.clone();
            }
            accounts::set(core, id, config)?;
        }
        Some("run") => accounts::run_for(core, id.to_owned())?,
        _ => return Err(AppError::message("无效的账号操作。")),
    }
    Ok(json!({
        "email": row["email"],
        "config": accounts::preferences(core, id),
        "state": accounts::snapshot_for(core, id),
        "wake": crate::automations::system_wake::snapshot(core)
    }))
}

/// Queue settings IPC at receipt so reads, edits and actions keep their WebView order.
pub fn queue_settings_request(
    window: WebviewWindow, command: String, args: Value,
    reply: impl FnOnce(Result<Value, AppError>) + Send + 'static,
) {
    let Some(state) = window.app_handle().core().cloned() else {
        reply(Err(AppError::message("应用尚未就绪")));
        return;
    };
    if window.label() != "panel" {
        reply(Err(AppError::message("拒绝非授权窗口的请求")));
        return;
    }
    state.post_job(Box::new(move |core| {
        if command != "meternest_inline_settings" && !core.monitor.inline_settings {
            reply(Err(AppError::message("设置页已关闭")));
            return;
        }
        let result = match command.as_str() {
            "meternest_settings_ready" => {
                if core.monitor.pending_settings.is_some() && core.monitor.pending_settings == args["page"].as_str() {
                    monitor::show_panel(core);
                    core.monitor.pending_settings = None;
                    let generation = core.monitor.reveal_generation;
                    // Fail open if WebKit suspends animation callbacks in an occluded panel.
                    core.handle.post_after(750, Box::new(move |core| {
                        if core.monitor.panel_visible && core.monitor.reveal_generation == generation {
                            crate::macos::panel::reveal(&core.app);
                        }
                    }));
                    Ok(json!(generation))
                } else {
                    Ok(Value::Null)
                }
            }
            "meternest_settings_painted" => {
                if core.monitor.panel_visible && args["generation"] == core.monitor.reveal_generation {
                    crate::macos::panel::reveal(&core.app);
                }
                Ok(Value::Null)
            }
            "meternest_inline_settings" => {
                core.monitor.inline_settings = args["open"] == true;
                if core.monitor.inline_settings {
                    Ok(json!(include_str!("../../ui/settings/index.html")))
                } else {
                    if core.monitor.panel_visible {
                        crate::macos::panel::reveal(&core.app);
                    }
                    monitor::resize_panel(core);
                    Ok(Value::Null)
                }
            }
            "meternest_client_proxy" => crate::client_proxy::command(core, &args),
            "meternest_settings_read" => Ok(settings_snapshot(core)),
            "meternest_workbuddy_accounts" => crate::workbuddy::accounts::command(core, &args),
            "meternest_codex_account_order" => crate::automations::scheduler::accounts::set_order(core, &args["ids"]).map(|()| Value::Null),
            "meternest_settings_save" => save_settings(core, &args["value"]),
            "meternest_account_automation" => account_automation(core, &args),
            _ => Err(AppError::message("未知的窗口请求")),
        };
        reply(result);
    }));
}

fn account_layout(window: WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    let label = window.label().to_owned();
    call(state, &label, &["panel"], move |core, tx| {
        let result = crate::codex_accounts::saved_accounts(core.store.codex_accounts_path()).map(|accounts| {
            let mut value = json!({"accounts":accounts, "detected":[]});
            crate::codex_accounts::quota::attach(&core.store, &mut value);
            let times = value["accounts"].as_array().into_iter().flatten()
                .filter_map(|row| row["id"].as_str())
                .map(|id| crate::automations::scheduler::accounts::preferences(core, id)["times"].clone())
                .max_by_key(|times| times.as_array().map_or(0, Vec::len));
            value["layoutTimes"] = times.unwrap_or_else(|| crate::prefs::default_automation()["codex"]["times"].clone());
            value
        });
        let _ = tx.send(result);
    })
}

pub fn dispatch(window: WebviewWindow, command: &str, args: Value) -> Result<Value, AppError> {
    let state = window.app_handle().core().cloned().ok_or_else(||AppError::message("应用尚未就绪"))?;
    let string = |key| args[key].as_str().map(str::to_owned).ok_or_else(||AppError::message("无效的窗口请求"));
    let num = |key| args[key].as_f64().ok_or_else(||AppError::message("无效的窗口请求"));
    match command {
        "codex_monitor_read" => codex_monitor_read(window,state),
        "codex_monitor_select" => codex_monitor_select(string("provider")?,window,state),
        "workbuddy_panel_switch" => {
            let id = string("id")?;
            let action = string("action")?;
            call(state, window.label(), &["panel"], move |core, tx| {
                let _ = tx.send(crate::workbuddy::accounts::panel_switch(core, &id, &action));
            })
        }
        "codex_switch_status" => call(state, window.label(), &["panel"], move |core, tx| {
            let status = crate::client_proxy::command(core, &json!({"action":"read"}))
                .map(|v| json!({"pid":v["pid"]}));
            let _ = tx.send(status);
        }),
        "workbuddy_launch" => call(state, window.label(), &["panel"], move |core, tx| {
            let _ = tx.send(crate::client_proxy::launch_workbuddy(core));
        }),
        "codex_proxy_launch" => call(state, window.label(), &["panel"], move |core, tx| {
            let _ = tx.send(crate::client_proxy::panel_launch(core, &args));
        }),
        "codex_monitor_refresh" => codex_monitor_refresh(string("provider")?,window,state),
        "codex_monitor_fit" => codex_monitor_fit(string("provider")?,num("height")?,window,state).map(|ok|json!(ok)),
        "codex_monitor_hide" => codex_monitor_hide(window,state).map(|ok|json!(ok)),
        "codex_monitor_open" => codex_monitor_open(string("url")?,window,state).map(|ok|json!(ok)),
        "meternest_codex_accounts" => {
            use crate::codex_accounts::Operation;
            let operation = match args["action"].as_str() {
                Some("list" | "refresh-all") => Operation::List,
                Some("layout") => return account_layout(window, state),
                Some("login-url" | "reopen-login") => {
                    let reopen = args["action"] == "reopen-login";
                    return call(state, window.label(), &["panel"], move |core, tx| {
                        let url = core.codex_login_url.as_deref();
                        let result = if reopen && !url.is_some_and(crate::macos::open_url) {
                            Err(AppError::message("无法打开浏览器。"))
                        } else {
                            Ok(json!(url))
                        };
                        let _ = tx.send(result);
                    });
                }
                Some("cancel-login") => return call(state, window.label(), &["panel"], move |core, tx| {
                    let accepted = core.codex_login_cancel.as_ref().is_some_and(|login| login.send(true).is_ok());
                    if accepted { core.codex_login_url = None; }
                    let _ = tx.send(Ok(json!(accepted)));
                }),
                Some("add") => Operation::Add,
                Some("import") => Operation::Import(string("id")?),
                Some("relogin") => Operation::Relogin(string("id")?),
                Some("switch") => Operation::Switch(string("id")?, args["pid"].as_i64().and_then(|pid| i32::try_from(pid).ok())),
                Some("remove") => Operation::Remove(string("id")?),
                _ => return Err(AppError::message("无效的账号操作。")),
            };
            codex_accounts(window, state, operation, args["action"] == "refresh-all")
        }


        "meternest_hover_ready" => meternest_hover_ready(window,state).map(|ok|json!(ok)),
        "meternest_hover_fit" => meternest_hover_fit(num("width")?,num("height")?,window,state).map(|ok|json!(ok)),
        "meternest_notification_authorize" => state.runtime.block_on(meternest_notification_authorize(window)).map(|ok|json!(ok)),
        "meternest_automation_state" => meternest_automation_state(window,state),
        "meternest_automation_run" => meternest_automation_run(string("source")?,window,state),
        "meternest_wake_manage" => meternest_wake_manage(string("action")?,window,state),
        _ => Err(AppError::message("未知的窗口请求")),
    }
}
