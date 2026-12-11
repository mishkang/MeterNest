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

fn public_feed_detail(id: String, provider: String, window: WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    call(state, window.label(), &["panel"], move |core, tx| {
        let (enabled, rows) = match provider.as_str() {
            "claude" => (core.monitor.enabled_providers["claude"] == true
                && core.monitor.state["showClaudeFeed"] == true, &core.monitor.state["claude"]["records"]),
            _ => (false, &Value::Null),
        };
        let allowed = enabled && rows.as_array().is_some_and(|rows| {
            rows.iter().any(|row| row["id"].as_str() == Some(id.as_str()))
        });
        if !allowed {
            let _ = tx.send(Err(AppError::message("该动态暂不可用")));
            return;
        }
        let proxy = core.proxy_url();
        let path = id;
        core.handle.spawn_task(async move {
            let result = monitor::claude::fetch_detail(&path, &proxy).await
                .ok_or_else(|| AppError::message("暂未读取到完整动态，请查看原文。"));
            let _ = tx.send(result);
        });
    })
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
        if core.monitor.enabled_providers["claude"] == true && core.monitor.state["showClaudeFeed"] == true {
            allowed.push(crate::monitor::claude::FEED_URL.to_owned());
            if let Some(records) = core.monitor.state["claude"]["records"].as_array() {
                allowed.extend(records.iter().filter_map(|record| record["link"].as_str()).map(str::to_owned));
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
    value["initialPage"] = json!(core.settings.selected_page);
    value["startupSupported"] = json!(core.packaged);
    {
    value["wakeState"] = crate::automations::system_wake::snapshot(core);
    value["automationState"] = crate::automations::scheduler::snapshot(core);
    }
    value
}

pub fn meternest_settings_read(window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["settings"], move |core, tx| {
        let _ = tx.send(Ok(settings_snapshot(core)));
    })
}

pub fn meternest_settings_save(value: Value, window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["settings"], move |core, tx| {
        let mut validated = match crate::prefs::validate_settings(&value) {
            Ok(validated) => validated,
            Err(message) => {
                let _ = tx.send(Err(AppError::message(message)));
                return;
            }
        };
        let previous = core.prefs();
        validated["automation"]["codex"] = previous["automation"]["codex"].clone();
        let open_at_login = validated["openAtLogin"].as_bool().unwrap_or(false);
        let previous_login = previous["openAtLogin"].as_bool().unwrap_or(false);
        let startup = (open_at_login != previous_login).then(|| crate::login_startup::LoginStartup::new(core.packaged));
        if let Some(startup) = &startup {
            if let Err(message) = startup.set_enabled(open_at_login) {
                let _ = tx.send(Err(AppError::message(message)));
                return;
            }
        }
        if let Err(error) = core.store.set("preferences", validated) {
            let message = if let Some(Err(rollback)) = startup.map(|startup| startup.set_enabled(previous_login)) {
                format!("{}。登录启动设置未能恢复：{}", error.message, rollback)
            } else {
                error.message
            };
            let _ = tx.send(Err(AppError::message(message)));
            return;
        }
        if previous["language"] != core.prefs()["language"] {
            crate::i18n::apply(core);
        }
        // onChanged: propagate to monitor, tray, scheduler and wake.
        crate::monitor::update_provider_settings(core);
        crate::monitor::update_tray_title(core);
        crate::monitor::update_refresh_settings(core);
        {
            crate::automations::scheduler::update_settings(core);
            crate::automations::system_wake::sync(core);
        }
        let _ = tx.send(Ok(settings_snapshot(core)));
    })
}

pub async fn meternest_notification_authorize(window: crate::desktop::WebviewWindow) -> Result<bool, AppError> {
    if window.label() != "settings" {
        return Err(AppError::message("无权执行此操作"));
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    crate::macos::notifications::request_authorization(window.app_handle(), move |granted| {
        let _ = sender.send(granted);
    }).map_err(|_| AppError::message("无法请求系统通知权限"))?;
    receiver.await.map_err(|_| AppError::message("无法获取系统通知权限"))
}

pub fn meternest_settings_fit(height: f64, window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<bool, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["settings"], move |core, tx| {
        if !height.is_finite() || !(100.0..=1200.0).contains(&height) {
            let _ = tx.send(Err(AppError::message("设置窗口尺寸无效")));
            return;
        }
        if let Some(settings) = core.app.get_webview_window("settings") {

            if let Err(error) = crate::macos::fit_settings(&settings, height) {
                let _ = tx.send(Err(error));
                return;
            }
        }
        let _ = tx.send(Ok(json!(true)));
    })
    .map(|_| true)
}

fn meternest_settings_ready(window: WebviewWindow) -> Result<Value, AppError> {
    if window.label() != "settings" {
        return Err(AppError::message("拒绝非授权窗口的请求"));
    }
    window.reveal_settings()?;
    Ok(json!(true))
}

pub fn meternest_wake_manage(action: String, window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    let window_label = window.label().to_string();
    if window_label != "settings" {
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
    call(state, &window_label, &["settings"], move |core, tx| {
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
    call(state, &window_label, &["settings"], move |core, tx| {
        let value = crate::automations::scheduler::run(core, &source);
        let _ = tx.send(Ok(value));
    })
}

fn codex_accounts(window: WebviewWindow, state: CoreHandle, operation: crate::codex_accounts::Operation) -> Result<Value, AppError> {
    let label = window.label().to_owned();
    call(state, &label, &["settings"], move |core, tx| {
        let changes_native = operation.changes_native();
        let browser_login = operation.browser_login();
        if browser_login && (core.codex_login_cancel.is_some() || !window.is_visible().unwrap_or(false)) {
            let _ = tx.send(Err(AppError::message("账号操作进行中，请稍候。")));
            return;
        }
        let reading = matches!(operation, crate::codex_accounts::Operation::List);
        let removed = if let crate::codex_accounts::Operation::Remove(id) = &operation {
            Some(id.clone())
        } else {
            None
        };
        if changes_native && (core.codex_switching || core.scheduler.busy.get("codex") == Some(&true)) {
            let _ = tx.send(Err(AppError::message("Codex 正在执行任务，请稍后再切换账号。")));
            return;
        }
        let cancel = browser_login.then(|| {
            let (sender, receiver) = tokio::sync::watch::channel(false);
            core.codex_login_cancel = Some(sender);
            receiver
        });
        let path = core.store.codex_accounts_path();
        let proxy = core.proxy_url();
        if changes_native {
            core.codex_switching = true;
        }
        let handle = core.handle.clone();
        handle.clone().spawn_task(async move {
            let (result, changed) = crate::codex_accounts::run(path, proxy, operation, cancel).await;
            handle.post_job(Box::new(move |core| {
                if browser_login {
                    core.codex_login_cancel = None;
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
                let result = result.map(|mut value| {
                    if let Some(id) = removed {
                        crate::codex_accounts::quota::forget(&mut core.store, &id);
                        crate::automations::scheduler::accounts::forget(core, &id);
                    }
                    crate::codex_accounts::quota::attach(&core.store, &mut value);
                    value
                });
                let read_quota = reading && result.is_ok();
                let result = match result {
                    Err(error) if error.code == "CODEX_LOGIN_CANCELLED" => Ok(json!({"cancelled":true})),
                    result => result,
                };
                let _ = tx.send(result);
                if read_quota {
                    monitor::refresh_provider(core, "codex", false);
                }
            }));
        });
    })
}

fn account_automation(window: WebviewWindow, state: CoreHandle, id: String, action: String, value: Value) -> Result<Value, AppError> {
    let label = window.label().to_owned();
    call(state, &label, &["settings"], move |core, tx| {
        use crate::automations::scheduler::accounts;
        let result = (|| {
            let catalog = crate::codex_accounts::saved_accounts(core.store.codex_accounts_path())?;
            let row = catalog.as_array().into_iter().flatten().find(|row| row["id"] == id)
                .ok_or_else(|| AppError::message("本机 Codex 登录已变化，请重新检测后再切换。"))?;
            match action.as_str() {
                "read" => {}
                "save" => accounts::set(core, &id, value)?,
                "run" => accounts::run_for(core, id.clone())?,
                _ => return Err(AppError::message("无效的账号操作。")),
            }
            Ok(json!({
                "email": row["email"],
                "config": accounts::preferences(core, &id),
                "state": accounts::snapshot_for(core, &id),
                "wake": crate::automations::system_wake::snapshot(core)
            }))
        })();
        let _ = tx.send(result);
    })
}

fn account_layout(window: WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    let label = window.label().to_owned();
    call(state, &label, &["settings"], move |core, tx| {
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
        "codex_monitor_refresh" => codex_monitor_refresh(string("provider")?,window,state),
        "codex_monitor_fit" => codex_monitor_fit(string("provider")?,num("height")?,window,state).map(|ok|json!(ok)),
        "codex_monitor_hide" => codex_monitor_hide(window,state).map(|ok|json!(ok)),
        "public_feed_detail" => public_feed_detail(string("id")?, string("provider")?, window, state),
        "codex_monitor_open" => codex_monitor_open(string("url")?,window,state).map(|ok|json!(ok)),
        "meternest_codex_accounts" => {
            use crate::codex_accounts::Operation;
            let operation = match args["action"].as_str() {
                Some("list") => Operation::List,
                Some("layout") => return account_layout(window, state),
                Some("cancel-login") => return call(state, window.label(), &["settings"], move |core, tx| {
                    let accepted = core.codex_login_cancel.as_ref().is_some_and(|login| login.send(true).is_ok());
                    let _ = tx.send(Ok(json!(accepted)));
                }),
                Some("add") => Operation::Add,
                Some("import") => Operation::Import(string("id")?),
                Some("relogin") => Operation::Relogin(string("id")?),
                Some("switch") => Operation::Switch(string("id")?),
                Some("remove") => Operation::Remove(string("id")?),
                _ => return Err(AppError::message("无效的账号操作。")),
            };
            codex_accounts(window, state, operation)
        }
        "meternest_account_automation" => account_automation(window, state, string("id")?, string("action")?, args["value"].clone()),
        "meternest_settings_read" => meternest_settings_read(window,state),
        "meternest_settings_save" => meternest_settings_save(args["value"].clone(),window,state),
        "meternest_settings_ready" => meternest_settings_ready(window),
        "meternest_settings_fit" => meternest_settings_fit(num("height")?,window,state).map(|ok|json!(ok)),
        "meternest_hover_ready" => meternest_hover_ready(window,state).map(|ok|json!(ok)),
        "meternest_hover_fit" => meternest_hover_fit(num("width")?,num("height")?,window,state).map(|ok|json!(ok)),
        "meternest_notification_authorize" => state.runtime.block_on(meternest_notification_authorize(window)).map(|ok|json!(ok)),
        "meternest_automation_state" => meternest_automation_state(window,state),
        "meternest_automation_run" => meternest_automation_run(string("source")?,window,state),
        "meternest_wake_manage" => meternest_wake_manage(string("action")?,window,state),
        _ => Err(AppError::message("未知的窗口请求")),
    }
}
