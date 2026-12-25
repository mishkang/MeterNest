pub(crate) mod codex_quota;
pub mod codex_binary;
pub mod data;
pub mod feed;
pub mod hover;
pub mod local_client;
pub mod reset_notifications;
pub mod tray_icon;
pub mod tray_title;

use crate::core::Core;
use crate::error::AppError;
use crate::macos;
use crate::monitor::data::{decode_feed_cache, encode_feed_cache, feed_error, merge_records, SOURCES};
use crate::monitor::hover::{hover_update, HoverState};
use crate::monitor::local_client::read_codex_with_account;
use crate::monitor::reset_notifications::{FeedNotification, FeedStage, ResetNotifications};
use crate::monitor::tray_title::hover_summary;
use crate::monitor::tray_title::tray_value_title;
use crate::util::{now_ms, to_iso};
use crate::workbuddy::standalone::StandaloneClient;
use serde_json::{json, Value};
use std::collections::HashMap;

const REFRESH_INTERVAL_MS: i64 = 10 * 60 * 1000;
const TRANSIENT_ERRORS: [&str; 6] = ["CODEX_TIMEOUT", "CODEX_CONNECTION", "CODEX_EXITED", "NETWORK_ERROR", "QUERY_TIMEOUT", "SESSION_CHANGED"];

pub struct Monitor {
    pub started: bool,
    pub disposed: bool,
    pub panel_created: bool,
    pub panel_loaded: bool,
    pub panel_visible: bool,
    pub inline_settings: bool,
    pub reveal_generation: u32,
    pub pending_settings: Option<&'static str>,
    open_panel_on_tray_release: bool,
    compact_heights: HashMap<(String, bool), f64>,
    single_provider_height: Option<f64>,
    pub network: bool,
    pub timer_gen: u64,
    pub workbuddy_pending: bool,
    workbuddy_refresh_after_checkin: bool,
    pub models_pending: bool,
    pub workbuddy_failures: u32,
    feed_failures: usize,
    feed_pending: Option<u64>,
    pub enabled_providers: Value,
    pub show_reset_feed: bool,
    pub show_workbuddy_history: bool,
    pub provider_epoch: HashMap<String, u64>,
    pub refresh_minutes: Value,
    pub last_refresh_at: HashMap<String, Option<i64>>,
    pub next_refresh_at: HashMap<String, Option<i64>>,
    pub feed_groups: Vec<(String, Vec<Value>)>,
    pub state: Value,
    pub(crate) codex_quota_session: Option<local_client::CodexSession>,
    pub(crate) subscription_requests: HashMap<String, u64>,
    codex_flight: Option<codex_quota::Flight>,
    account_read_retries: usize,
    codex_sample_proxy: Option<String>,
    startup_codex_quota: Option<(local_client::CodexSession, Value, i64)>,
    notifications: ResetNotifications,
    pub hover: HoverState,
}

impl Monitor {
    pub fn new(saved_preferences: &Value, notification_history: Value, feed_cache: Value) -> Monitor {
        let prefs = crate::prefs::read_preferences(saved_preferences);
        let enabled_providers = crate::prefs::normalize_enabled_providers(prefs.get("enabledProviders").cloned().unwrap_or_default());
        let show_reset_feed = prefs.get("showResetFeed").and_then(Value::as_bool).unwrap_or(true);
        let show_workbuddy_history = prefs.get("showWorkBuddyHistory").and_then(Value::as_bool).unwrap_or(true);
        let refresh_minutes = crate::prefs::normalize_refresh_minutes(prefs.get("refreshMinutes").cloned().unwrap_or(Value::Null));
        let provider = first_provider(&enabled_providers);
        let state = json!({
            "showResetFeed": show_reset_feed,
            "showWorkBuddyHistory": show_workbuddy_history,
            "enabledProviders": enabled_providers.clone(),
            "refreshMinutes": refresh_minutes.clone(),
            "provider": provider,
            "loading": false,
            "accountLoading": false,
            "feedLoading": false,
            "records": [],
            "sources": [],
            "account": null,
            "accountError": "",
            "updatedAt": null,
            "feedUpdatedAt": null,
            "workbuddy": { "loading": false, "account": null, "error": "", "updatedAt": null },
            "models": { "loading": false, "items": [], "error": "", "updatedAt": null }
        });
        let cached_feed = decode_feed_cache(feed_cache, now_ms());
        let cached_records = cached_feed.as_ref().map(|(records, _)| records.as_slice());
        let mut monitor = Monitor {
            started: false,
            disposed: false,
            panel_created: false,
            panel_loaded: false,
            panel_visible: false,
            inline_settings: false,
            reveal_generation: 0,
            pending_settings: None,
            open_panel_on_tray_release: false,
            compact_heights: HashMap::new(),
            single_provider_height: None,
            network: false,
            timer_gen: 0,
            workbuddy_pending: false,
            workbuddy_refresh_after_checkin: false,
            models_pending: false,
            workbuddy_failures: 0,
            feed_failures: 0,
            feed_pending: None,
            enabled_providers,
            show_reset_feed,
            show_workbuddy_history,
            provider_epoch: HashMap::from([("codex".into(), 0), ("workbuddy".into(), 0), ("feed".into(), 0)]),
            refresh_minutes,
            last_refresh_at: HashMap::from([("codex".into(), None), ("feed".into(), None), ("workbuddy".into(), None), ("models".into(), None)]),
            next_refresh_at: HashMap::from([("codex".into(), None), ("feed".into(), None), ("workbuddy".into(), None), ("models".into(), None)]),
            feed_groups: Vec::new(),
            state,
            codex_quota_session: None,
            subscription_requests: HashMap::new(),
            codex_flight: None,
            account_read_retries: 0,
            codex_sample_proxy: None,
            startup_codex_quota: None,
            notifications: ResetNotifications::new(notification_history, cached_records),
            hover: HoverState::default(),
        };
        // Cached public feed records display immediately.
        if show_reset_feed {
            if let Some((records, updated_at)) = cached_feed {
                monitor.state["records"] = Value::Array(records.clone());
                monitor.state["feedUpdatedAt"] = json!(updated_at);
                monitor.feed_groups.push((SOURCES[0].id.to_string(), records));
            }
        }
        monitor
    }
}

fn first_provider(providers: &Value) -> &'static str {
    ["codex", "workbuddy"].into_iter().find(|name| providers[name] == true).unwrap_or("codex")
}

fn epoch_of(core: &Core, provider: &str) -> u64 {
    *core.monitor.provider_epoch.get(provider).unwrap_or(&0)
}

pub(crate) fn enabled(core: &Core, provider: &str) -> bool {
    let monitor = &core.monitor;
    match provider {
        "feed" => {
            monitor.enabled_providers.get("codex").and_then(Value::as_bool).unwrap_or(false) && monitor.show_reset_feed
        }
        "models" => {
            monitor.enabled_providers.get("workbuddy").and_then(Value::as_bool).unwrap_or(false) && monitor.show_workbuddy_history
        }
        "codex" | "workbuddy" => monitor.enabled_providers[provider] == true,
        _ => false,
    }
}

fn valid_request(core: &Core, provider: &str, epoch: u64) -> bool {
    !core.monitor.disposed && enabled(core, provider) && epoch_of(core, provider) == epoch
}

pub(crate) fn interval_of(core: &Core, provider: &str) -> i64 {
    core.monitor
        .refresh_minutes
        .get(provider)
        .and_then(Value::as_i64)
        .unwrap_or(10)
        .max(1)
        .saturating_mul(60000)
}

fn display_state(core: &Core) -> Value {
    let mut state = core.monitor.state.clone();
    crate::workbuddy::accounts::apply_fallback(core, &mut state["workbuddy"]);
    apply_startup_codex_quota(&mut state, core.monitor.startup_codex_quota.as_ref());
    state
}

pub fn snapshot(core: &Core) -> Value {
    let mut state = display_state(core);
    state["theme"] = core.prefs()["theme"].clone();
    state["loading"] = state["accountLoading"].clone();
    if core.monitor.panel_created {
        state["workbuddyPreviews"] = crate::workbuddy::accounts::previews(core);
        if let Ok(accounts) = crate::codex_accounts::saved_accounts(core.store.codex_accounts_path()) {
            let active = core.monitor.visible_codex_session().map(|session| session.account_key.as_str());
            state["previewAccounts"] = json!(accounts.as_array().into_iter().flatten().map(|row| {
                let id = row["id"].as_str().unwrap_or_default();
                let cached = crate::codex_accounts::quota::startup_view(&core.store, id)
                    .map(|(account, at)| json!({"account":account,"updatedAt":to_iso(at),"accountFromStartupCache":true}));
                json!({"id":id,"email":row["email"],"plan":row["plan"],"active":active == Some(id),"preview":cached})
            }).collect::<Vec<_>>());
        }
    }

    let now = now_ms();
    if let Some(records) = state["records"].as_array_mut() {
        for record in records {
            let label = record["stage"].as_str().and_then(FeedStage::from_feed)
                .map(|stage| stage.display_label(record, now));
            record["stageLabel"] = json!(label);
        }
    }
    state
}

pub fn publish(core: &mut Core) {
    if core.monitor.disposed {
        return;
    }
    let state = snapshot(core);
    if core.monitor.panel_created {
        if let Some(panel) = core.app.get_webview_window("panel") {
            let _ = panel.emit("codex-monitor-updated", &state);
        }
    }
    crate::automations::scheduler::on_quota_update(core, core.monitor.state.clone());
    hover_update(core, hover_summary(&state, crate::i18n::resolve(&core.prefs())));
    update_tray_title(core);
}

pub fn update_tray_title(core: &mut Core) {
    if core.monitor.disposed {
        return;
    }
    let prefs = core.prefs();
    let state = display_state(core);
    let title = tray_value_title(&state, &prefs);

    let _ = core.app.run_on_main_thread(move || {
        if let Some(mtm) = objc2_foundation::MainThreadMarker::new() {
            if title.is_empty() {
                macos::apply_tray_title(None, mtm);
            } else {
                macos::apply_tray_title(Some(&title), mtm);
            }
        }
    });
}

/// One deadline timer for both providers; manual refresh moves only that
/// provider's deadline and background reads never switch the visible tab.
fn schedule_refresh(core: &mut Core) {
    core.monitor.timer_gen += 1;
    let generation = core.monitor.timer_gen;
    if core.monitor.disposed || !core.monitor.network {
        return;
    }
    let now = now_ms();
    let mut deadlines: Vec<i64> = Vec::new();
    let codex_enabled = core.monitor.enabled_providers.get("codex").and_then(Value::as_bool).unwrap_or(false);
    if codex_enabled && !core.codex_switching {
        if core.monitor.codex_flight.is_none() {
            deadlines.push(core.monitor.next_refresh_at.get("codex").copied().flatten().unwrap_or(now));
        }
        if enabled(core, "feed") && core.monitor.feed_pending.is_none() {
            deadlines.push(core.monitor.next_refresh_at.get("feed").copied().flatten().unwrap_or(now));
        }
    }
    let workbuddy_enabled = core.monitor.enabled_providers.get("workbuddy").and_then(Value::as_bool).unwrap_or(false);
    if workbuddy_enabled && !core.monitor.workbuddy_pending && !core.workbuddy_accounts.switching {
        deadlines.push(core.monitor.next_refresh_at.get("workbuddy").copied().flatten().unwrap_or(now));
    }
    if enabled(core, "models") && !core.monitor.models_pending {
        deadlines.push(core.monitor.next_refresh_at.get("models").copied().flatten().unwrap_or(now));
    }
    if deadlines.is_empty() {
        return;
    }
    let delay = (deadlines.iter().copied().min().unwrap_or(now) - now).clamp(0, 2147483647);
    let handle = core.handle.clone();
    handle.post_after(delay, Box::new(move |core: &mut Core| {
        if core.monitor.timer_gen != generation {
            return;
        }
        refresh_background(core);
        schedule_refresh(core);
    }));
}

pub fn update_refresh_settings(core: &mut Core) {
    if core.monitor.disposed {
        return;
    }
    let prefs = core.prefs();
    let next = crate::prefs::normalize_refresh_minutes(prefs.get("refreshMinutes").cloned().unwrap_or(Value::Null));
    let mut changed = false;
    for provider in ["codex", "workbuddy", "feed", "models"] {
        let value = next.get(provider).and_then(Value::as_i64).unwrap_or(10);
        if core.monitor.refresh_minutes.get(provider).and_then(Value::as_i64) != Some(value) {
            changed = true;
            core.monitor.refresh_minutes[provider] = json!(value);
            // Preserve initial/login delays and running requests.
            if core.monitor.last_refresh_at.get(provider).copied().flatten().is_some() {
                let last = core.monitor.last_refresh_at.get(provider).copied().flatten().unwrap_or(0);
                core.monitor.next_refresh_at.insert(provider.to_string(), Some(last.saturating_add(interval_of(core, provider))));
            }
        }
    }
    if !changed {
        return;
    }
    core.monitor.state["refreshMinutes"] = core.monitor.refresh_minutes.clone();
    schedule_refresh(core);
    publish(core);
}

pub fn update_provider_settings(core: &mut Core) {
    if core.monitor.disposed {
        return;
    }
    let prefs = core.prefs();
    let next = crate::prefs::normalize_enabled_providers(prefs.get("enabledProviders").cloned().unwrap_or_default());
    let next_feed = prefs.get("showResetFeed").and_then(Value::as_bool).unwrap_or(true);
    let next_history = prefs.get("showWorkBuddyHistory").and_then(Value::as_bool).unwrap_or(true);
    let mut changed = false;
    if next_feed != core.monitor.show_reset_feed {
        changed = true;
        *core.monitor.provider_epoch.get_mut("feed").unwrap() += 1;
        core.monitor.feed_failures = 0;
        core.monitor.state["sources"] = json!([]);
        core.monitor.last_refresh_at.insert("feed".into(), None);
        core.monitor.next_refresh_at.insert("feed".into(), None);
    }
    if next_history != core.monitor.show_workbuddy_history {
        changed = true;
        *core.monitor.provider_epoch.get_mut("workbuddy").unwrap() += 1;
        core.monitor.workbuddy_failures = 0;
        for key in ["workbuddy", "models"] {
            core.monitor.last_refresh_at.insert(key.into(), None);
            core.monitor.next_refresh_at.insert(key.into(), None);
        }
    }
    for source in ["codex", "workbuddy"] {
        let next_value = next.get(source).and_then(Value::as_bool).unwrap_or(true);
        let current = core.monitor.enabled_providers.get(source).and_then(Value::as_bool).unwrap_or(true);
        if next_value == current {
            continue;
        }
        changed = true;
        *core.monitor.provider_epoch.get_mut(source).unwrap() += 1;
        if source == "codex" {
            *core.monitor.provider_epoch.get_mut("feed").unwrap() += 1;
            core.monitor.feed_failures = 0;
            core.monitor.state["sources"] = json!([]);
        }
        for key in if source == "codex" { ["codex", "feed"] } else { ["workbuddy", "models"] } {
            core.monitor.last_refresh_at.insert(key.into(), None);
            core.monitor.next_refresh_at.insert(key.into(), None);
        }
        if source == "workbuddy" {
            core.monitor.workbuddy_failures = 0;
        }
    }
    if !changed {
        return;
    }
    core.monitor.enabled_providers = next;
    core.monitor.show_reset_feed = next_feed;
    core.monitor.show_workbuddy_history = next_history;
    core.monitor.state["showResetFeed"] = json!(next_feed);
    core.monitor.state["showWorkBuddyHistory"] = json!(next_history);
    if !enabled(core, "models") {
        core.monitor.state["models"]["loading"] = json!(false);
    }
    if !enabled(core, "feed") {
        core.monitor.state["feedLoading"] = json!(false);
    }
    core.monitor.state["enabledProviders"] = core.monitor.enabled_providers.clone();
    let provider = core.monitor.state.get("provider").and_then(Value::as_str).unwrap_or("codex").to_string();
    if !enabled(core, &provider) {
        let fallback = first_provider(&core.monitor.enabled_providers);
        core.monitor.state["provider"] = json!(fallback);
    }
    crate::monitor::hover::hide(core);
    resize_panel(core);
    publish(core);
    schedule_refresh(core);
    // Newly enabled sources query now, even if another source has a delay.
    refresh_background(core);
}

pub fn update_network_settings(core: &mut Core, previous_proxy: &str) {
    if core.proxy_url() == previous_proxy || !core.monitor.network || core.monitor.disposed {
        return;
    }
    // A newly configured connection owns its result, even after switching back
    // to a previously used proxy while a request is still running.
    for source in ["codex", "feed"] {
        *core.monitor.provider_epoch.get_mut(source).unwrap() += 1;
        core.monitor.last_refresh_at.insert(source.into(), None);
        core.monitor.next_refresh_at.insert(source.into(), None);
    }
    core.monitor.feed_pending = None;
    core.monitor.feed_failures = 0;
    core.monitor.state["sources"] = json!([]);
    core.monitor.state["feedLoading"] = json!(false);
    refresh_provider(core, "codex", true);
    schedule_refresh(core);
}

pub fn refresh_background(core: &mut Core) {
    refresh_provider(core, "codex", false);
    refresh_provider(core, "workbuddy", false);
    refresh_models(core, false);
}

pub fn refresh_models(core: &mut Core, force: bool) -> Value {
    if core.monitor.disposed || !core.monitor.network || !enabled(core, "models") {
        return snapshot(core);
    }
    if core.monitor.models_pending {
        return snapshot(core);
    }
    let due = core.monitor.next_refresh_at.get("models").copied().flatten();
    if !force && due.map(|at| now_ms() < at).unwrap_or(false) {
        return snapshot(core);
    }
    let epoch = epoch_of(core, "workbuddy");
    core.monitor.state["models"]["loading"] = json!(true);
    publish(core);
    core.monitor.models_pending = true;
    let handle = core.handle.clone();
    let app = core.app.clone();
    handle.clone().spawn_task(async move {
        let result: Result<Vec<Value>, AppError> = async {
            let mut client = StandaloneClient::new(app.clone());
            client.models().await
        }
        .await;
        handle.post_job(Box::new(move |core: &mut Core| {
            let valid = valid_request(core, "workbuddy", epoch) && enabled(core, "models");
            core.monitor.models_pending = false;
            if valid {
                match result {
                    Ok(models) => {
                        core.monitor.state["models"]["items"] = Value::Array(models);
                        core.monitor.state["models"]["error"] = json!("");
                        core.monitor.state["models"]["updatedAt"] = json!(to_iso(now_ms()));
                    }

                    Err(error) => {
                        let clear = matches!(error.code.as_str(), "AUTH_REQUIRED" | "AUTH_EXPIRED" | "SESSION_CHANGED" | "UNSUPPORTED_ACCOUNT");
                        if clear {
                            core.monitor.state["models"]["items"] = json!([]);
                            core.monitor.state["models"]["updatedAt"] = json!(null);
                        }
                        let base = if error.code == "UNSUPPORTED_RUNTIME" {
                            "当前 WorkBuddy 版本的模型配置暂不可读取。".to_string()
                        } else if crate::workbuddy::message(&error.code).is_some() {
                            crate::workbuddy::message(&error.code).unwrap().to_string()
                        } else {
                            "模型配置暂不可用，请检查网络或 WorkBuddy 版本后刷新。".to_string()
                        };
                        let has_items = core.monitor.state["models"]["items"].as_array().map(|items| !items.is_empty()).unwrap_or(false);
                        core.monitor.state["models"]["error"] = json!(if has_items { format!("{} 显示上次成功结果，当前倍率尚未确认。", base) } else { base });
                    }
                }
                core.monitor.last_refresh_at.insert("models".into(), Some(now_ms()));
                core.monitor.next_refresh_at.insert("models".into(), Some(now_ms().saturating_add(interval_of(core, "models"))));
            }
            core.monitor.state["models"]["loading"] = json!(false);
            publish(core);
            schedule_refresh(core);
        }));
    });
    snapshot(core)
}

pub fn refresh_workbuddy_after_checkin(core: &mut Core) {
    if core.monitor.workbuddy_pending {
        core.monitor.workbuddy_refresh_after_checkin = true;
    } else {
        refresh_workbuddy(core, true);
    }
}

impl Monitor {
    pub(crate) fn invalidate_workbuddy_session(&mut self) {
        *self.provider_epoch.get_mut("workbuddy").unwrap() += 1;
        self.state["workbuddy"]["account"] = Value::Null;
        self.state["workbuddy"]["updatedAt"] = Value::Null;
    }
}

pub fn refresh_workbuddy(core: &mut Core, force: bool) -> Value {
    if core.workbuddy_accounts.switching || core.monitor.disposed || !core.monitor.network || !enabled(core, "workbuddy") {
        return snapshot(core);
    }
    if core.monitor.workbuddy_pending {
        return snapshot(core);
    }
    let due = core.monitor.next_refresh_at.get("workbuddy").copied().flatten();
    if !force && due.map(|at| now_ms() < at).unwrap_or(false) {
        return snapshot(core);
    }
    crate::workbuddy::accounts::sync_desktop_name(core);
    crate::workbuddy::accounts::sync_desktop_archive(core);
    let epoch = epoch_of(core, "workbuddy");
    let desktop_id = crate::workbuddy::accounts::desktop_id();
    if crate::workbuddy::accounts::refresh_authorized(core, desktop_id.as_deref(), force) {
        let now = now_ms();
        core.monitor.state["workbuddy"]["independent"] = json!(true);
        core.monitor.state["workbuddy"]["account"] = Value::Null;
        core.monitor.state["workbuddy"]["updatedAt"] = Value::Null;
        core.monitor.state["workbuddy"]["error"] = json!("");
        core.monitor.state["workbuddy"]["loading"] = json!(false);
        core.monitor.last_refresh_at.insert("workbuddy".into(), Some(now));
        core.monitor.next_refresh_at.insert("workbuddy".into(), Some(now.saturating_add(interval_of(core, "workbuddy"))));
        publish(core);
        schedule_refresh(core);
        return snapshot(core);
    }
    core.monitor.state["workbuddy"]["independent"] = json!(false);
    let include_details = core.monitor.show_workbuddy_history;
    core.monitor.state["workbuddy"]["loading"] = json!(true);
    publish(core);
    core.monitor.workbuddy_pending = true;
    let handle = core.handle.clone();
    let app = core.app.clone();
    handle.clone().spawn_task(async move {

        // One retry per query for transient failures, never a login refresh.
        let read = || async {
            let mut client = StandaloneClient::new(app.clone());
            client.credits(include_details).await
        };
        let result = match read().await {
            Ok(value) => Ok(value),
            Err(error) => {
                if TRANSIENT_ERRORS.contains(&error.code.as_str()) {
                    read().await.map_err(|retry| {
                        let mut retry_error = retry;
                        if retry_error.account_identity.is_none() {
                            retry_error.account_identity = error.account_identity.clone();
                        }
                        retry_error
                    })
                } else {
                    Err(error)
                }
            }
        };
        handle.post_job(Box::new(move |core: &mut Core| {
            let valid = valid_request(core, "workbuddy", epoch);
            let mut retry_delay: Option<i64> = None;
            if valid {
                match result {
                    Ok(crate::workbuddy::WorkBuddyResult::Credits(account)) => {
                        crate::workbuddy::accounts::remember_desktop(core, desktop_id.as_deref(), &account);
                        core.monitor.workbuddy_failures = 0;
                        core.monitor.state["workbuddy"]["account"] = account;
                        let (updated_at, error) = (json!(to_iso(now_ms())), "");
                        core.monitor.state["workbuddy"]["error"] = json!(error);
                        core.monitor.state["workbuddy"]["updatedAt"] = updated_at;
                    }
                    Ok(_) => {}
                    Err(error) => {
                        if TRANSIENT_ERRORS.contains(&error.code.as_str()) {
                            core.monitor.workbuddy_failures = (core.monitor.workbuddy_failures + 1).min(6);
                            retry_delay = Some((30000 * (1 << (core.monitor.workbuddy_failures - 1))).min(REFRESH_INTERVAL_MS));
                        } else {
                            core.monitor.workbuddy_failures = 0;
                        }
                        let cached = TRANSIENT_ERRORS.contains(&error.code.as_str())
                            && core.monitor.state["workbuddy"]["account"].get("status").and_then(Value::as_str) == Some("ready");
                        let message = if let Some(text) = crate::workbuddy::message(&error.code) {
                            text.to_string()
                        } else {
                            "积分暂不可读，请先在本机启动 WorkBuddy 并登录，再刷新。若仍失败，可能是网络异常或客户端接口已变化。".to_string()
                        };
                        if !cached {
                            core.monitor.state["workbuddy"]["account"] = json!(null);
                            core.monitor.state["workbuddy"]["updatedAt"] = json!(null);
                        }
                        core.monitor.state["workbuddy"]["error"] = json!(if cached { format!("{} 显示上次成功结果，当前积分尚未确认。", message) } else { message.clone() });
                        if error.code == "UNSUPPORTED_RUNTIME" {
                            crate::workbuddy::accounts::refresh_authorized(core, desktop_id.as_deref(), false);
                        }
                        if matches!(error.code.as_str(), "AUTH_REQUIRED" | "AUTH_EXPIRED" | "SESSION_CHANGED" | "UNSUPPORTED_ACCOUNT") {
                            core.monitor.state["models"]["items"] = json!([]);
                            core.monitor.state["models"]["updatedAt"] = json!(null);
                            core.monitor.state["models"]["error"] = json!(message.clone());
                        }
                    }
                }
            }
            core.monitor.workbuddy_pending = false;
            let refresh_after_checkin = std::mem::take(&mut core.monitor.workbuddy_refresh_after_checkin);
            core.monitor.state["workbuddy"]["loading"] = json!(false);
            if valid {
                core.monitor.last_refresh_at.insert("workbuddy".into(), Some(now_ms()));
                core.monitor.next_refresh_at.insert("workbuddy".into(), Some(now_ms().saturating_add(retry_delay.unwrap_or_else(|| interval_of(core, "workbuddy")))));
            }
            publish(core);
            if refresh_after_checkin {
                refresh_workbuddy(core, true);
            }
            schedule_refresh(core);
        }));
    });
    snapshot(core)
}

pub fn refresh_provider(core: &mut Core, provider: &str, force: bool) -> Value {
    refresh_provider_inner(core, provider, force, false)
}

fn refresh_provider_inner(core: &mut Core, provider: &str, force: bool, panel_click: bool) -> Value {
    if core.monitor.disposed || !core.monitor.network {
        return snapshot(core);
    }
    if !enabled(core, provider) {
        return snapshot(core);
    }
    if provider == "workbuddy" {
        return refresh_workbuddy(core, force);
    }
    if core.codex_switching {
        return snapshot(core);
    }
    let time = now_ms();
    let usage_due = (force || core.monitor.codex_flight.is_none()) && (force
        || time >= core.monitor.next_refresh_at.get("codex").copied().flatten().unwrap_or(0));
    let feed_due = enabled(core, "feed") && core.monitor.feed_pending.is_none()
        && (force || time >= core.monitor.next_refresh_at.get("feed").copied().flatten().unwrap_or(0));
    if !usage_due && !feed_due {
        return snapshot(core);
    }
    let feed_epoch = epoch_of(core, "feed");
    if feed_due {
        core.monitor.feed_pending = Some(feed_epoch);
        core.monitor.state["feedLoading"] = json!(true);
    }
    if usage_due && panel_click {
        codex_quota::refresh_windows(core);
    } else if usage_due {
        codex_quota::refresh(core);
    }
    publish(core);
    if feed_due {
        let handle = core.handle.clone();
        let proxy = core.proxy_url();
        handle.clone().spawn_task(async move {
            let results = futures::future::join_all(
                SOURCES.iter().map(|source| crate::monitor::feed::fetch_source(source, &proxy))
            ).await;
            handle.post_job(Box::new(move |core: &mut Core| {
                if core.monitor.feed_pending != Some(feed_epoch) {
                    return;
                }
                let valid = valid_request(core, "feed", feed_epoch);
                let mut retry_delay = None;
                if valid {
                    let mut sources = Vec::new();
                    let mut new_groups: Vec<(&'static str, Vec<Value>)> = Vec::new();
                    let mut any_ok = false;
                    let mut transient_failure = false;
                    for (index, result) in results.into_iter().enumerate() {
                        let source = &SOURCES[index];
                        match result {
                            Ok(records) => {
                                any_ok = true;
                                new_groups.push((source.id, records));
                                sources.push(json!({ "name": source.name, "url": source.home, "ok": true, "error": "" }));
                            }
                            Err(error) => {
                                transient_failure |= feed::is_retryable(&error);
                                sources.push(json!({ "name": source.name, "url": source.home, "ok": false, "error": feed_error(&error) }));
                            }
                        }
                    }
                    // Successful fetches replace their source group; failures
                    // keep the previous records for the merge.
                    let mut all_groups: Vec<Vec<Value>> = Vec::new();
                    let mut merged_groups: Vec<(String, Vec<Value>)> = Vec::new();
                    for source in SOURCES.iter() {
                        if let Some((_, records)) = new_groups.iter().find(|(id, _)| *id == source.id) {
                            all_groups.push(records.clone());
                            merged_groups.push((source.id.to_string(), records.clone()));
                        } else if let Some((_, records)) = core.monitor.feed_groups.iter().find(|(id, _)| id == source.id) {
                            all_groups.push(records.clone());
                            merged_groups.push((source.id.to_string(), records.clone()));
                        }
                    }
                    if any_ok {
                        let records = merge_records(all_groups);
                        let now = now_ms();
                        let updated_at = to_iso(now);
                        core.monitor.state["records"] = Value::Array(records.clone());
                        core.monitor.state["feedUpdatedAt"] = json!(updated_at);
                        core.monitor.feed_groups = merged_groups;
                        let mut tracker = core.monitor.notifications.clone();
                        let notifications = tracker.observe(&records, now);
                        let cache = encode_feed_cache(&records, &updated_at);
                        // Save the last observed stages with their feed snapshot.
                        let saved = core.store.set_all([
                            ("resetFeedCache", cache),
                            ("resetNotificationHistory", tracker.history()),
                        ]);
                        if saved.is_ok() {
                            core.monitor.notifications = tracker;
                            show_reset_notifications(core, notifications, feed_epoch);
                        }
                    }
                    core.monitor.state["sources"] = Value::Array(sources);
                    retry_delay = feed::retry_delay(&mut core.monitor.feed_failures, transient_failure);
                }
                core.monitor.feed_pending = None;
                core.monitor.state["feedLoading"] = json!(false);
                finish_feed_refresh(core, feed_epoch, retry_delay);
            }));
        });
    }
    snapshot(core)
}

fn finish_feed_refresh(core: &mut Core, epoch: u64, retry_delay: Option<i64>) {
    let provider = "feed";
    if valid_request(core, provider, epoch) {
        let now = now_ms();
        let normal_interval = interval_of(core, provider);
        let delay = retry_delay.map_or(normal_interval, |retry| retry.min(normal_interval));
        core.monitor.last_refresh_at.insert(provider.to_string(), Some(now));
        core.monitor.next_refresh_at.insert(provider.to_string(), Some(now.saturating_add(delay)));
    }
    publish(core);
    schedule_refresh(core);
}

pub fn codex_login_change_finished(core: &mut Core, changed: bool) {
    if changed {
        *core.monitor.provider_epoch.get_mut("codex").unwrap() += 1;
        core.monitor.clear_codex_quota();
        core.monitor.state["accountError"] = json!("");
        core.monitor.next_refresh_at.insert("codex".into(), None);
        publish(core);
        refresh_provider(core, "codex", false);
    }
    schedule_refresh(core);
}

impl Monitor {
    fn clear_codex_quota(&mut self) {
        self.codex_quota_session = None;
        self.startup_codex_quota = None;
        self.codex_sample_proxy = None;
        self.state["account"] = Value::Null;
        self.state["updatedAt"] = Value::Null;
    }

    fn can_keep_codex_quota(&self, error: &AppError) -> bool {
        retain_codex_cache(error)
            && self.state["account"]["status"] == "ready"
            && self.codex_quota_session.as_ref().is_some_and(|session|
                error.account_identity.as_deref() == Some(session.account_key.as_str())
            )
    }
}

fn apply_startup_codex_quota(state: &mut Value, cache: Option<&(local_client::CodexSession, Value, i64)>) {
    if state["account"].is_null() || state["account"]["status"] == "unavailable" {
        if let Some((_, account, sampled_at)) = cache {
            if state["account"]["status"] == "unavailable" {
                state["accountError"] = state["account"]["message"].clone();
            }
            state["account"] = account.clone();
            state["updatedAt"] = json!(to_iso(*sampled_at));
            state["accountFromStartupCache"] = json!(true);
        }
    }
}

fn restore_startup_codex_quota(core: &mut Core) {
    if !enabled(core, "codex") || !crate::codex_accounts::quota::has_saved_quota(&core.store) {
        return;
    }
    let epoch = epoch_of(core, "codex");
    let handle = core.handle.clone();
    handle.clone().spawn_task(async move {
        let Some(session) = local_client::read_codex_session().await else { return };
        handle.post_job(Box::new(move |core| {
            if !valid_request(core, "codex", epoch) || core.codex_switching
                || !core.monitor.state["account"].is_null()
                || core.monitor.state["accountError"] != ""
            {
                return;
            }
            if let Some((account, at)) = crate::codex_accounts::quota::startup_view(&core.store, &session.account_key) {
                core.monitor.startup_codex_quota = Some((session, account, at));
                publish(core);
            }
        }));
    });
}
 
impl Monitor {
    fn visible_codex_session(&self) -> Option<&local_client::CodexSession> {
        self.codex_quota_session.as_ref().or_else(|| self.startup_codex_quota.as_ref().map(|(session, _, _)| session))
    }
}

fn check_panel_codex_login(core: &mut Core) {
    if !core.monitor.network || core.codex_switching || !enabled(core, "codex") {
        return;
    }
    let Some(session) = core.monitor.visible_codex_session() else { return };
    let previous = session.account_key.clone();
    let revision = session.revision.clone();
    let epoch = epoch_of(core, "codex");
    let handle = core.handle.clone();
    handle.clone().spawn_task(async move {
        let current = local_client::read_codex_session().await;
        if current.as_ref().is_some_and(|session| session.account_key == previous) {
            return;
        }
        handle.post_job(Box::new(move |core| {
            if !core.codex_switching && valid_request(core, "codex", epoch)
                && core.monitor.visible_codex_session().is_some_and(|session|
                    session.account_key == previous && session.revision == revision
                )
            {
                codex_login_change_finished(core, true);
            }
        }));
    });
}

// account/read can return an internal RPC error while the local client starts.
// Do not treat an expired login, rate limit or unverified identity as transient.
fn transient_account_read(error: &AppError) -> bool {
    error.code == "CODEX_REQUEST_FAILED" && error.status == Some(1)
        && error.account_identity.as_deref().is_some_and(|id| !id.is_empty())
        && error.quota_diagnostic.as_ref().is_some_and(|d| {
            d["rpcCode"] == -32603 && matches!(d["messageCategory"].as_str(),
                Some("other" | "connection" | "timeout" | "proxy"))
        })
}

fn retain_codex_cache(error: &AppError) -> bool {
    retryable_codex_error(error) || transient_account_read(error)
}

fn retryable_codex_error(error: &AppError) -> bool {
    TRANSIENT_ERRORS.contains(&error.code.as_str())
        || (error.code == "CODEX_REQUEST_FAILED" && error.status == Some(2))
}

async fn read_with_retry(proxy: &str) -> Result<(Value, Option<local_client::CodexSession>), AppError> {
    let error = match read_codex_with_account(proxy).await {
        Err(error) if retryable_codex_error(&error) => error,
        result => return result,
    };

    if error.code == "CODEX_REQUEST_FAILED" {
        // The account was read successfully, but the quota request failed.
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }

    read_codex_with_account(proxy).await
}

fn show_reset_notifications(core: &Core, notifications: Vec<FeedNotification>, _epoch: u64) {
    if notifications.is_empty() {
        return;
    }
    if !core.packaged {
        return;
    }

    let language = crate::i18n::resolve(&core.prefs());
    let messages = notifications.into_iter().map(|notification| {
        let stage = crate::i18n::text(language, notification.label);
        let title = crate::i18n::format(language, "Codex 公开额度动态 · {0}", &[stage]);
        let event = crate::i18n::text(language, &notification.title);
        let body = if notification.summary.trim().is_empty() {
            event.to_owned()
        } else {
            format!("{event}\n{}", notification.summary.trim())
        };
        (title, body)
    }).collect::<Vec<_>>();

    {
        let handle = core.handle.clone();
        if let Err(error) = macos::notifications::request_authorization(&core.app, move |granted| {
            if granted {
                handle.post_job(Box::new(move |core| {
                    if valid_request(core, "feed", _epoch) {
                        macos::notifications::show_feed(&core.app, messages);
                    }
                }));
            }
        }) {
            eprintln!("MeterNest: could not request permission for public quota notifications: {error}");
        }
    }

}

pub fn open_feed_from_notification(core: &mut Core) {
    if enabled(core, "feed") {
        core.monitor.state["provider"] = json!("codex");
        show_panel(core);
    }
}

pub fn select_provider(core: &mut Core, provider: &str, force: bool) -> Result<Value, AppError> {
    if core.monitor.disposed || !core.monitor.network {
        return Ok(snapshot(core));
    }
    if !matches!(provider, "codex" | "workbuddy") {
        return Err(AppError::message("不支持的额度来源"));
    }
    if !enabled(core, provider) {
        return Err(AppError::message("该来源已隐藏"));
    }
    let changed = core.monitor.state.get("provider").and_then(Value::as_str) != Some(provider);
    core.monitor.state["provider"] = json!(provider);
    if changed {
        resize_panel(core);
        publish(core);
    }
    Ok(refresh_provider(core, provider, force))
}

pub fn refresh(core: &mut Core, provider: &str) -> Value {
    if provider == "models" {
        return refresh_models(core, true);
    }
    if provider == "workbuddy" {
        let _ = select_provider(core, provider, true);
    } else if provider == "codex" {
        return refresh_provider_inner(core, "codex", true, true);
    }
    snapshot(core)
}

pub fn show_panel(core: &mut Core) {
    crate::monitor::hover::hide(core);
    if core.monitor.disposed {
        return;
    }
    core.monitor.open_panel_on_tray_release = false;
    if !crate::windows::ensure_panel_window(core) {
        return;
    }
    resize_panel(core);
    core.monitor.panel_visible = true;
    if let Some(panel) = core.app.get_webview_window("panel") {
        core.monitor.reveal_generation = core.monitor.reveal_generation.wrapping_add(1);
        macos::panel::show(&panel, core.monitor.pending_settings.is_some());
    }
    if core.monitor.panel_loaded {
        if let Some(panel) = core.app.get_webview_window("panel") {
            let _ = panel.emit("codex-monitor-reset-expanded", ());
        }
    }
    let provider = core.monitor.state.get("provider").and_then(Value::as_str).unwrap_or("codex").to_string();
    check_panel_codex_login(core);
    let _ = select_provider(core, &provider, false);
    {
        let handle = core.handle.clone();
        let _ = core.app.run_on_main_thread(move || { crate::macos::power::register_escape(handle); });
    }
}

pub fn hide_panel(core: &mut Core) {
    dismiss_panel(core, false);
}

pub fn hide_on_focus_loss(core: &mut Core) {
    dismiss_panel(core, core.monitor.panel_visible && core.monitor.inline_settings);
}

fn dismiss_panel(core: &mut Core, preserve_settings: bool) {
    core.monitor.open_panel_on_tray_release = false;
    if !core.monitor.panel_visible && core.monitor.pending_settings.is_none() {
        return;
    }
    core.monitor.panel_visible = false;
    core.monitor.pending_settings = None;
    // The settings document owns its navigation, scroll position and pending login.
    if !preserve_settings {
        if let Some(panel) = core.app.get_webview_window("panel") {
            let _ = panel.emit("panel-hidden", ());
        }
    }
    {
        let _ = core.app.run_on_main_thread(crate::macos::power::unregister_escape);
        macos::panel::hide(&core.app);
    }
}

pub fn toggle(core: &mut Core) {
    crate::monitor::hover::hide(core);
    if core.monitor.disposed {
        return;
    }
    if core.monitor.panel_visible {
        hide_panel(core);
        return;
    }
    show_panel(core);
}

pub fn on_tray_left_press(core: &mut Core) {
    if core.monitor.pending_settings.is_some() { hide_panel(core); }
    crate::monitor::hover::hide(core);
    if core.monitor.panel_visible {
        hide_panel(core);
    } else {
        core.monitor.open_panel_on_tray_release = true;
    }
}

pub fn on_tray_left_release(core: &mut Core) {
    if std::mem::take(&mut core.monitor.open_panel_on_tray_release) {
        show_panel(core);
    }
}

fn cursor_point(app: &crate::desktop::AppHandle) -> Option<(f64, f64)> {
    use std::sync::mpsc::channel;
    let (tx, rx) = channel();
    app.run_on_main_thread(move || {
        let value = objc2_foundation::MainThreadMarker::new().map(macos::cursor_screen_point);
        let _ = tx.send(value);
    })
    .ok()?;
    rx.recv().ok()?
}

fn compact_panel(core: &Core, provider: &str) -> bool {
    match provider {
        "codex" => !core.monitor.show_reset_feed,
        _ => !core.monitor.show_workbuddy_history,
    }
}

fn has_provider_tabs(core: &Core) -> bool {
    enabled(core, "codex") && enabled(core, "workbuddy")
}

pub fn resize_panel(core: &mut Core) {
    if core.monitor.inline_settings || !core.monitor.panel_created {
        return;
    }
    let provider = core.monitor.state["provider"].as_str().unwrap_or("codex");
    let tabs = has_provider_tabs(core);
    let height = if compact_panel(core, provider) {
        core.monitor.compact_heights.get(&(provider.to_owned(), tabs))
            .copied().unwrap_or(if tabs { 400.0 } else { 360.0 })
    } else if tabs {
        crate::windows::PANEL_HEIGHT
    } else {
        core.monitor.single_provider_height.unwrap_or(crate::windows::PANEL_HEIGHT)
    };

    apply_panel_height(core, height);
}

fn apply_panel_height(core: &mut Core, height: f64) {
    let fallback_area = macos::ScreenFrame { x: 0.0, y: 0.0, width: 1440.0, height: 900.0, frame_x: 0.0, frame_y: 0.0, frame_width: 1440.0, frame_height: 900.0 };
    let (mut anchor, area) = match screen_geometry(&core.app) {
        Some(value) => value,
        None => ((0.0, 0.0, 1.0, 1.0), fallback_area),
    };
    if !(anchor.2 > 0.0 && anchor.3 > 0.0) {
        let (x, y) = cursor_point(&core.app).unwrap_or((0.0, 0.0));
        anchor = (x, y, 1.0, 1.0);
    }
    let bounds = crate::windows::position_panel(anchor, area, height);
    macos::panel::set_bounds(&core.app, bounds);
}

fn screen_geometry(app: &crate::desktop::AppHandle) -> Option<((f64, f64, f64, f64), macos::ScreenFrame)> {
    use std::sync::mpsc::channel;
    let (tx, rx) = channel();
    app.run_on_main_thread(move || {
        let value = objc2_foundation::MainThreadMarker::new().and_then(|mtm| {
            let anchor = macos::tray_bounds(mtm)?;
            let area = macos::work_area_for(anchor, mtm);
            Some((anchor, area))
        });
        let _ = tx.send(value);
    })
    .ok()?;
    rx.recv().ok()?
}

pub fn on_escape_key(core: &mut Core) {
    if core.monitor.inline_settings {
        if let Some(panel) = core.app.get_webview_window("panel") {
            let _ = panel.emit("settings-back", ());
        }
    } else if core.monitor.panel_visible {
        if let Some(panel) = core.app.get_webview_window("panel") {
            if core.monitor.panel_loaded && panel.emit("panel-escape", ()).is_ok() {
                return;
            }
        }
        hide_panel(core);
    }
}

pub fn fit_panel_height(core: &mut Core, provider: &str, height: f64) -> Result<bool, AppError> {
    if !(240.0..=crate::windows::PANEL_HEIGHT).contains(&height) {
        return Err(AppError::message("额度窗口尺寸无效"));
    }
    if !matches!(provider, "codex" | "workbuddy")
        || core.monitor.state["provider"].as_str() != Some(provider)
    {
        return Ok(false);
    }
    let height = height.ceil();
    let tabs = has_provider_tabs(core);
    let previous = if compact_panel(core, provider) {
        core.monitor.compact_heights.insert((provider.to_owned(), tabs), height)
    } else if !tabs {
        core.monitor.single_provider_height.replace(height)
    } else {
        return Ok(false);
    };
    if previous != Some(height) {
        resize_panel(core);
    }
    Ok(true)
}

pub fn start(core: &mut Core, delay_initial_query: bool) -> bool {
    if core.monitor.started || core.monitor.disposed {
        return core.monitor.started;
    }
    if core.app.tray().is_none() {
        return false;
    }
    core.monitor.network = true;
    core.monitor.started = true;
    restore_startup_codex_quota(core);
    update_tray_title(core);
    if delay_initial_query {
        // Register the tray immediately, but let login-time networking/proxies
        // settle before any automatic query.
        let first_query_at = now_ms() + 10000;
        for provider in ["codex", "feed", "workbuddy", "models"] {
            core.monitor.next_refresh_at.insert(provider.to_string(), Some(first_query_at));
        }
        schedule_refresh(core);
    } else {
        refresh_background(core);
    }
    true
}

pub fn dispose(core: &mut Core) {
    if core.monitor.disposed {
        return;
    }
    core.monitor.disposed = true;
    core.monitor.timer_gen += 1;
    crate::monitor::hover::dispose(core);
    let _ = core.app.run_on_main_thread(crate::macos::power::unregister_escape);
    if core.monitor.panel_created {
        if let Some(panel) = core.app.get_webview_window("panel") {
            macos::panel::dispose(&panel);
            let _ = panel.destroy();
        }
    }
    core.monitor.panel_created = false;
    core.monitor.panel_visible = false;
    core.monitor.feed_groups.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_feed_loads_without_a_startup_warning() {
        let updated_at = to_iso(now_ms());
        let cache = json!({
            "version": 1,
            "source": SOURCES[0].id,
            "updatedAt": updated_at,
            "events": [{
                "id": "sample-reset", "tool": "codex", "type": "usage_reset",
                "stage": "scheduled", "announcedAt": updated_at, "title": "Test reset"
            }]
        });
        let monitor = Monitor::new(&Value::Null, Value::Null, cache);
        assert_eq!(monitor.state["records"].as_array().unwrap().len(), 1);
        assert_eq!(monitor.state["feedUpdatedAt"], updated_at);
        assert_eq!(monitor.state["sources"], json!([]));
    }

    #[test]
    fn warmup_panel_fallback_never_replaces_a_fresh_reading() {
        let session = local_client::CodexSession { account_key: "a".into(), revision: "v1".into() };
        let old = json!({"status":"ready","identity":"old","resetCredits":1});
        let cache = (session, old.clone(), 123000);
        let raw = json!({"account":{"status":"unavailable","message":"missing windows"}});
        let mut view = raw.clone();
        apply_startup_codex_quota(&mut view, Some(&cache));
        assert_eq!(view["account"], old);
        assert_eq!(view["updatedAt"], to_iso(123000));
        assert_eq!(view["accountFromStartupCache"], true);
        assert_eq!(view["accountError"], "missing windows");
        assert_eq!(raw["account"]["status"], "unavailable");
        let fresh = json!({"account":{"status":"ready","identity":"new","plan":"plus","resetCredits":0},
            "updatedAt":to_iso(456000),"accountError":""});
        let mut panel = fresh.clone();
        apply_startup_codex_quota(&mut panel, Some(&cache));
        assert_eq!(panel, fresh);
    }

    #[test]
    fn codex_cache_requires_the_same_verified_account_and_workspace() {
        let mut monitor = Monitor::new(&Value::Null, Value::Null, Value::Null);
        monitor.state["account"] = json!({
            "status":"ready","identity":"same@example.test",
            "buckets":[{"id":"codex","primary":{"remainingPercent":87}}]
        });
        let prefs = json!({"showTrayValue":true,"trayValueSource":"codex"});
        assert_eq!(tray_value_title(&monitor.state, &prefs), "87%");
        monitor.codex_quota_session = Some(local_client::CodexSession {
            account_key: "workspace-a".into(), revision: "revision".into(),
        });
        let mut error = AppError::with_status("CODEX_REQUEST_FAILED", "", 2);
        for identity in [None, Some(""), Some("same@example.test"), Some("workspace-b")] {
            error.account_identity = identity.map(str::to_owned);
            assert!(!monitor.can_keep_codex_quota(&error));
        }
        error.account_identity = Some("workspace-a".into());
        assert!(monitor.can_keep_codex_quota(&error));
        monitor.clear_codex_quota();
        assert!(monitor.state["account"].is_null());
        assert!(monitor.state["updatedAt"].is_null());
        assert_eq!(tray_value_title(&monitor.state, &prefs), "—");
        assert!(!monitor.can_keep_codex_quota(&error));
    }

    #[test]
    fn retries_quota_request_failure_after_account_read() {
        assert!(retryable_codex_error(&AppError::with_status("CODEX_REQUEST_FAILED", "", 2)));
        assert!(retryable_codex_error(&AppError::new("CODEX_TIMEOUT", "")));
        assert!(!retryable_codex_error(&AppError::with_status("CODEX_REQUEST_FAILED", "", 1)));
        assert!(!retryable_codex_error(&AppError::with_status("CODEX_AUTH_REQUIRED", "", 2)));
        assert!(!retryable_codex_error(&AppError::with_status("CODEX_UNSUPPORTED", "", 2)));
    }
}
