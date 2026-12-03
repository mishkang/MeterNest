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
        #[cfg(target_os = "macos")]
        let opened = crate::macos::open_url(&url);
        #[cfg(target_os = "windows")]
        let opened = crate::win::open_url(&url);
        let _ = tx.send(if opened { Ok(json!(true)) } else { Err(AppError::message("不允许打开此地址")) });
    })
    .map(|_| true)
}

#[cfg(target_os = "macos")]
pub fn meternest_hover_ready(window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<bool, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["hover"], move |core, tx| {
        crate::monitor::hover::on_page_ready(core);
        let _ = tx.send(Ok(json!(true)));
    })
    .map(|_| true)
}

#[cfg(target_os = "macos")]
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
    #[cfg(target_os = "macos")]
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
        let validated = match crate::prefs::validate_settings(&value) {
            Ok(validated) => validated,
            Err(message) => {
                let _ = tx.send(Err(AppError::message(message)));
                return;
            }
        };
        #[cfg(target_os = "macos")]
        if validated["automation"]["codex"]["wake"].as_bool().unwrap_or(false) && !crate::automations::system_wake::snapshot(core).get("installed").and_then(Value::as_bool).unwrap_or(false) {
            let _ = tx.send(Err(AppError::message("请先授权安装系统唤醒组件")));
            return;
        }
        #[cfg(target_os = "macos")]
        if validated["automation"]["codex"]["onReset"].as_bool().unwrap_or(false)
            && !crate::automations::scheduler::codex_window_supported(core)
        {
            let _ = tx.send(Err(AppError::message("请关闭“每周和5小时窗口到期预热”后保存。")));
            return;
        }
        let previous = core.prefs();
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
        #[cfg(target_os = "macos")]
        {
            crate::automations::scheduler::update_settings(core);
            crate::automations::system_wake::sync(core);
        }
        let _ = tx.send(Ok(settings_snapshot(core)));
    })
}

#[cfg(target_os = "macos")]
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
            #[cfg(target_os = "windows")]
            crate::win::fit_settings(&settings, height);
            #[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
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
                    let mut prefs = core.store.get("preferences");
                    if prefs.get("automation").and_then(|a| a.get("codex")).and_then(|c| c.get("wake")).and_then(Value::as_bool) == Some(true) {
                        prefs["automation"]["codex"]["wake"] = json!(false);
                        let _ = core.store.set("preferences", prefs.clone());
                        crate::automations::scheduler::update_settings(core);
                    }
                }
                let _ = tx.send(reply.map_err(AppError::message));
            }));
        });
    }));
    rx.recv().map_err(|_| AppError::message("应用已退出"))?
}

#[cfg(target_os = "macos")]
pub fn meternest_automation_state(window: crate::desktop::WebviewWindow, state: CoreHandle) -> Result<Value, AppError> {
    let window_label = window.label().to_string();
    call(state, &window_label, &["settings"], move |core, tx| {
        crate::automations::scheduler::restore_workbuddy_state(core, true);
        let mut value = crate::automations::scheduler::snapshot(core);
        value["wake"] = crate::automations::system_wake::snapshot(core);
        let _ = tx.send(Ok(value));
    })
}

#[cfg(target_os = "macos")]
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
        "codex_monitor_open" => codex_monitor_open(string("url")?,window,state).map(|ok|json!(ok)),
        "meternest_settings_read" => meternest_settings_read(window,state),
        "meternest_settings_save" => meternest_settings_save(args["value"].clone(),window,state),
        "meternest_settings_ready" => meternest_settings_ready(window),
        "meternest_settings_fit" => meternest_settings_fit(num("height")?,window,state).map(|ok|json!(ok)),
        #[cfg(target_os = "macos")]
        "meternest_hover_ready" => meternest_hover_ready(window,state).map(|ok|json!(ok)),
        #[cfg(target_os = "macos")]
        "meternest_hover_fit" => meternest_hover_fit(num("width")?,num("height")?,window,state).map(|ok|json!(ok)),
        #[cfg(target_os = "macos")]
        "meternest_notification_authorize" => state.runtime.block_on(meternest_notification_authorize(window)).map(|ok|json!(ok)),
        #[cfg(target_os = "macos")]
        "meternest_automation_state" => meternest_automation_state(window,state),
        #[cfg(target_os = "macos")]
        "meternest_automation_run" => meternest_automation_run(string("source")?,window,state),
        #[cfg(target_os = "macos")]
        "meternest_wake_manage" => meternest_wake_manage(string("action")?,window,state),
        _ => Err(AppError::message("未知的窗口请求")),
    }
}
