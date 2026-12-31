use super::*;
use crate::codex_accounts::{self, AutomationProfile};

const CONFIGS: &str = "codexAccountAutomation";
const ACCOUNT_ORDER: &str = "codexAccountOrder";

#[derive(Default)]
pub(super) struct Background {
    pub(super) identifying_native: bool,
    pub(super) running: Option<String>,
    sending: bool,
    manual_order: std::collections::VecDeque<String>,
    manual_native: Option<String>,
    requested_accounts: std::collections::HashSet<String>,
    last_poll: HashMap<String, i64>,
    last_task_check: HashMap<String, i64>,
    support: HashMap<String, Value>,
    messages: HashMap<String, String>,
}

fn configured(core: &Core) -> Map<String, Value> {
    core.store.get(CONFIGS).as_object().cloned().unwrap_or_default()
}

fn stored_order(core: &Core) -> Vec<String> {
    core.store.get(ACCOUNT_ORDER).as_array().into_iter().flatten()
        .filter_map(Value::as_str).map(str::to_owned).collect()
}

pub fn set_order(core: &mut Core, value: &Value) -> Result<(), AppError> {
    let requested = value.as_array().ok_or_else(|| AppError::message("无效的账号排序。"))?;
    let known: std::collections::HashSet<String> = codex_accounts::saved_accounts(core.store.codex_accounts_path())?
        .as_array().into_iter().flatten().filter_map(|row| row["id"].as_str()).map(str::to_owned).collect();
    let mut seen = std::collections::HashSet::new();
    let mut order = Vec::new();
    for item in requested {
        let id = item.as_str().filter(|id| !id.is_empty()).ok_or_else(|| AppError::message("无效的账号排序。"))?;
        if known.contains(id) && seen.insert(id.to_owned()) {
            order.push(id.to_owned());
        }
    }
    core.store.set(ACCOUNT_ORDER, json!(order))?;
    tick_background(core, now_ms());
    arm(core);
    Ok(())
}

pub fn preferences(core: &Core, id: &str) -> Value {
    configured(core).remove(id).unwrap_or_else(|| crate::prefs::default_automation()["codex"].clone())
}

pub(super) fn native_id(core: &Core) -> Option<&str> {
    core.scheduler.display_keys.get("codex").and_then(Option::as_deref)
}

fn migrate_preferences(prefs: &mut Value, entries: &mut Map<String, Value>, id: &str) -> bool {
    let legacy = prefs["automation"]["codex"].clone();
    let defaults = crate::prefs::default_automation()["codex"].clone();
    let normalize = |codex: &Value| crate::prefs::normalize_automation(json!({"codex":codex}))["codex"].clone();
    if legacy.is_null() || normalize(&legacy) == normalize(&defaults) {
        return false;
    }
    entries.entry(id.to_owned()).or_insert(legacy);
    prefs["automation"]["codex"] = defaults;
    true
}

pub(super) fn migrate(core: &mut Core, id: &str) {
    let mut prefs = core.prefs();
    let mut entries = configured(core);
    if migrate_preferences(&mut prefs, &mut entries, id)
        && core.store.set_all([("preferences", prefs.clone()), (CONFIGS, json!(entries))]).is_ok() {
        core.scheduler.preferences = prefs;
    }
}

fn new_account_defaults() -> Value {
    json!({"notify":true, "onReset":true, "daily":false, "wake":true,
        "times":["06:00","11:02","16:05","21:06"]})
}

pub fn initialize_new(core: &mut Core, id: &str) -> Result<(), AppError> {
    if configured(core).contains_key(id) {
        return Ok(());
    }
    // Store the preference even when the helper is absent. Scheduling still requires authorization.
    persist(core, id, new_account_defaults())
}

pub fn set(core: &mut Core, id: &str, value: Value) -> Result<(), AppError> {
    let input = json!({"codex":value, "workbuddy":{"daily":false}});
    let new = crate::prefs::validate_automation(input).map_err(AppError::message)?["codex"].clone();
    if enabled(&new, "wake") && !enabled(&preferences(core, id), "wake")
        && !enabled(&super::super::system_wake::snapshot(core), "installed") {
        return Err(AppError::message("请先授权安装系统唤醒组件"));
    }
    persist(core, id, new)
}

fn persist(core: &mut Core, id: &str, new: Value) -> Result<(), AppError> {
    let mut entries = configured(core);
    entries.insert(id.into(), new);
    core.store.set(CONFIGS, json!(entries))?;
    core.scheduler.background.last_task_check.remove(id);
    if native_id(core) == Some(id) {
        core.scheduler.codex_ready_scan = true;
        if !core.scheduler.busy_manual.get("codex").copied().unwrap_or(false) {
            *core.scheduler.epochs.get_mut("codex").unwrap() += 1;
        }
    }
    publish(core);
    tick(core);
    Ok(())
}

pub fn forget(core: &mut Core, id: &str) {
    let mut entries = configured(core);
    if entries.remove(id).is_some() {
        let _ = core.store.set(CONFIGS, json!(entries));
    }
    core.scheduler.background.last_task_check.remove(id);
    core.scheduler.background.last_poll.remove(id);
    core.scheduler.background.requested_accounts.remove(id);
    core.scheduler.background.manual_order.retain(|key| key != id);
    core.scheduler.background.messages.remove(id);
    core.scheduler.background.support.remove(id);
    publish(core);
}

pub fn clear_wake(core: &mut Core) -> Result<(), AppError> {
    let mut prefs = core.prefs();
    let mut entries = configured(core);
    for value in entries.values_mut() {
        value["wake"] = json!(false);
    }
    prefs["automation"]["codex"]["wake"] = json!(false);
    core.store.set_all([("preferences", prefs.clone()), (CONFIGS, json!(entries))])?;
    core.scheduler.preferences = prefs;
    publish(core);
    Ok(())
}

fn enabled(config: &Value, field: &str) -> bool {
    config[field].as_bool().unwrap_or(false)
}

fn active(config: &Value) -> bool {
    enabled(config, "onReset") || enabled(config, "daily")
}

fn native_busy(core: &Core) -> bool {
    enabled(&core.scheduler.state["codex"], "checking") || core.scheduler.busy.get("codex") == Some(&true)
}

// One read-only verification. Never send another conversation on a missing sample.
pub(super) fn verify_later(core: &Core, id: String, completed: i64) {
    let handle = core.handle.clone();
    handle.clone().spawn_task(async move {
        tokio::time::sleep(std::time::Duration::from_millis(VERIFY_DELAY_MS as u64)).await;
        handle.post_job(Box::new(move |core| {
            let history = record(core, "codex", &id);
            if core.scheduler.disposed || !scheduler_enabled(core, "codex")
                || history["pendingWindow"] != true || history["warmupAt"] != completed { return; }
            if native_id(core) == Some(&id) {
                crate::monitor::codex_quota::after_warmup(core, id, |_, _| {});
            } else if core.scheduler.background.last_poll.contains_key(&id) {
                core.scheduler.background.requested_accounts.insert(id);
                arm(core);
            }
        }));
    });
}

fn next_task(config: &Value, history: &Value, now: i64) -> Option<i64> {
    let times = config["times"].as_array().into_iter().flatten()
        .filter(|_| enabled(config, "daily"))
        .filter_map(|clock| next_local_slot(now, clock.as_str()?));
    let windows = [reset_deadline(history), history["weeklyWindowEnd"].as_i64()].into_iter().flatten()
        .filter(|_| enabled(config, "onReset"))
        .filter(|end| *end > now);
    times.chain(windows).min()
}

// The list uses the last attempt in this process, never a persisted sample
// timestamp. This both forces a startup check and consumes stale deadlines
// even when the server returns the previous window or the request fails.
fn list_deadline(row: &Value, last: Option<i64>, now: i64, interval: i64) -> i64 {
    let Some(last) = last else { return now };
    let resets = row["quota"]["windows"].as_array().into_iter().flatten()
        .filter(|w| matches!(w["windowDurationMins"].as_f64(), Some(300.0 | 10080.0)))
        .filter_map(|w| w["resetsAt"].as_f64())
        .map(|seconds| (seconds * 1000.0) as i64);
    resets.chain(row["subscriptionUntil"].as_i64())
        .filter(|&at| at > last)
        .fold(last.saturating_add(interval), i64::min)
}

fn next_background_check(task: Option<i64>, poll: i64,
    settle: i64, online: bool, wake_only: bool) -> Option<i64> {
    if wake_only { return task; }
    task.into_iter().chain(online.then_some(poll)).min().map(|at| at.max(settle))
}

pub(crate) fn record_native_sample(core: &mut Core, id: &str, account: Option<&Value>, at: i64) {
    let interval = crate::monitor::interval_of(core, "codexList");
    if native_id(core) != Some(id) || core.scheduler.background.last_poll.get(id)
        .is_none_or(|last| at >= last.saturating_add(interval)) {
        core.scheduler.background.last_poll.insert(id.to_owned(), at);
        let plan = account.and_then(|value| value["plan"].as_str()).unwrap_or("");
        codex_accounts::subscription::refresh(core, Some(id), plan, false);
    }
    // An unsuccessful startup read already sets last_poll. It must not
    // prevent the first successful warm-up from filling in plan and credits.
    if let Some(account) = account {
        codex_accounts::quota::publish_full(core, id, account, at);
    }
}

fn sort_candidates(rows: &mut [(i64, String, bool)], order: &[String]) {
    rows.sort_by_key(|(at, id, _)| {
        (*at, order.iter().position(|ordered| ordered == id).unwrap_or(usize::MAX))
    });
}

fn candidates(core: &Core, now: i64, wake_only: bool) -> Vec<(i64, String, bool)> {
    if !scheduler_enabled(core, "codex") || core.scheduler.disposed
        || (!wake_only && (core.scheduler.background.identifying_native || core.scheduler.background.running.is_some() || native_busy(core)
            || super::super::system_wake::waiting_for_scheduled_resume(core))) {
        return Vec::new();
    }
    let settle = super::super::system_wake::settling_deadline(core, now).unwrap_or(0);
    if !wake_only && core.monitor.network {
        if let Some(id) = core.scheduler.background.manual_order.front() {
            return vec![(now.max(settle), id.clone(), true)];
        }
    }
    let configs = configured(core);
    if wake_only && configs.is_empty() { return Vec::new(); }
    let Ok(catalog) = codex_accounts::saved_accounts(core.store.codex_accounts_path()) else { return Vec::new() };
    let mut catalog = Value::Object(Map::from_iter([("accounts".into(), catalog)]));
    if !wake_only {
        codex_accounts::quota::attach(&core.store, &mut catalog);
    }
    let mut rows: Vec<_> = catalog["accounts"].as_array().into_iter().flatten().filter_map(|row| {
        let id = row["id"].as_str()?;
        let last = core.scheduler.background.last_poll.get(id).copied();
        let interval = crate::monitor::interval_of(core, "codexList");
        if native_id(core) == Some(id) {
            // The panel owns regular native quota reads. Keep early deadlines.
            let poll = list_deadline(row, last, now, i64::MAX);
            // Startup and explicit refresh already request the local quota.
            return (last.is_some() && !wake_only && core.monitor.network)
                .then(|| (poll.max(settle), id.to_owned(), false));
        }
        let poll = list_deadline(row, last, now, interval);
        if enabled(row, "needsLogin") { return None; }
        let task = configs.get(id).filter(|config| active(config)).and_then(|config| {
            if wake_only && !enabled(config, "wake") { return None; }
            let history = record_const(core, "codex", id);
            let due = next_task(config, &history, now);
            if wake_only { due } else { Some(check_at(core, id, config, &history, now, due)) }
        });
        let at = next_background_check(task, poll, settle, core.monitor.network, wake_only)?;
        let list_request = !wake_only && core.monitor.network && at > now
            && core.scheduler.background.requested_accounts.contains(id);
        Some((if list_request { now.max(settle) } else { at }, id.to_owned(), list_request))
    }).collect();
    sort_candidates(&mut rows, &stored_order(core));
    rows
}

pub(super) fn background_deadline(core: &Core, now: i64, wake_only: bool) -> Option<i64> {
    candidates(core, now, wake_only).into_iter().map(|(at, _, _)| at).min()
}

fn check_at(core: &Core, id: &str, config: &Value, history: &Value, now: i64, future: Option<i64>) -> i64 {
    let scheduled = core.scheduler.background.last_task_check.get(id)
        .map(|last| last.saturating_add(crate::monitor::interval_of(core, "codexList")))
        .unwrap_or(now);
    let due = due_codex_keys_for(config, true, history, now);
    if due.is_empty() && !enabled(config, "onReset") {
        return future.unwrap_or(i64::MAX);
    }
    if scheduled <= now || due.is_empty() {
        return scheduled.min(future.unwrap_or(i64::MAX));
    }
    let scanned_at = history["lastStartedAt"].as_i64().unwrap_or(0);
    let newest_due = due.iter().filter_map(|key| key.split_once(':'))
        .filter_map(|(kind, timestamp)| match kind {
            "reset" => timestamp.parse::<i64>().ok()?.checked_add(RESET_DELAY),
            "weekly" => timestamp.parse::<i64>().ok(),
            _ => None,
        }).max().unwrap_or(0);
    let overdue_daily = enabled(config, "daily") && config["times"].as_array().into_iter().flatten()
        .filter_map(|clock| local_slot(now, clock.as_str()?))
        .any(|slot| slot > scanned_at && slot <= now && now - slot <= 3600000);
    if newest_due > scanned_at || overdue_daily { now } else { scheduled }
}

fn refresh_order(rows: &Value, order: &[String], running: Option<&str>) -> std::collections::VecDeque<String> {
    let mut ids: Vec<_> = rows.as_array().into_iter().flatten()
        .filter(|row| !enabled(row, "needsLogin"))
        .filter_map(|row| row["id"].as_str())
        .filter(|id| Some(*id) != running)
        .collect();
    ids.sort_by_key(|id| order.iter().position(|key| key == id).unwrap_or(usize::MAX));
    ids.into_iter().map(str::to_owned).collect()
}

pub(crate) fn list_pending(core: &Core) -> bool {
    let bg = &core.scheduler.background;
    bg.running.is_some() || !bg.manual_order.is_empty() || !bg.requested_accounts.is_empty()
}

pub(crate) fn refresh_saved(core: &mut Core, catalog: &Value) {
    let rows = &catalog["accounts"];
    let order = stored_order(core);
    for row in rows.as_array().into_iter().flatten() {
        let Some(id) = row["id"].as_str() else { continue };
        if enabled(row, "needsLogin") {
            log_list_check(core, id, "账号需重新登录", Value::Null);
        } else if core.scheduler.background.running.as_deref() == Some(id) {
            log_list_check(core, id, "账号任务进行中", Value::Null);
        }
    }
    let bg = &mut core.scheduler.background;
    bg.manual_order = refresh_order(rows, &order, bg.running.as_deref());
    let detected = catalog["detected"].as_array().into_iter().flatten();
    bg.manual_native = rows.as_array().into_iter().flatten().chain(detected)
        .find(|row| enabled(row, "active")).and_then(|row| row["id"].as_str()).map(str::to_owned);
    // The separate detected section follows saved accounts.
    if let Some(id) = &bg.manual_native {
        if bg.running.as_ref() != Some(id) && !bg.manual_order.contains(id) {
            bg.manual_order.push_back(id.clone());
        }
    }
    tick_background(core, now_ms());
    arm(core);
}

// Older caches discarded confirmed windows whenever usage rounded to zero.
// Never fall back past a more recent, unconfirmed warm-up.
fn confirmed_window(history: &Value, now: i64) -> Option<(i64, i64)> {
    let entry = history["warmupLog"].as_array()?.last()?;
    let completed = entry["completedAt"].as_i64()?;
    if entry["confirmed"] != true || completed <= 0 || completed >= now {
        return None;
    }
    let end = entry["verification"]["end"].as_i64().or_else(|| entry["after"]["end"].as_i64())?;
    if end <= now || end > completed.saturating_add(FIVE_HOURS_MS + RESET_DELAY) {
        return None;
    }
    Some((end, completed))
}

fn early_reset_key(quota: &Value, prior: Option<(i64, i64)>, history: &Value, now: i64) -> Result<String, &'static str> {
    let window = window_of(quota).ok_or("缺少5小时窗口")?;
    if weekly_window_of(quota).is_some_and(|w| w["used"].as_f64().is_some_and(|u| u >= 100.0)) {
        return Err("周额度已用尽");
    }
    if window["used"] != 0.0 { return Err("当前窗口已有用量"); }
    let started = window["sample"]["startedAt"].as_i64().ok_or("缺少查询时间")?;
    let fresh_end = window["end"].as_i64().ok_or("缺少恢复时间")?;
    if !is_idle_window(Some(&window), now) { return Err("当前窗口未空闲"); }
    if fresh_end > started + FIVE_HOURS_MS + RESET_DELAY { return Err("新恢复时间超出窗口范围"); }
    let (end, observed) = prior.ok_or("缺少已确认的旧窗口")?;
    if end <= now { return Err("旧窗口已自然到期"); }
    if observed >= started { return Err("缺少刷新前的有效记录"); }
    if fresh_end <= end + RESET_DELAY { return Err("恢复时间未明显后移"); }
    let trigger = format!("early-reset:{end}");
    if history["keys"].as_array().is_some_and(|keys| keys.iter().any(|k| k == &trigger)) {
        return Err("该窗口已安排补预热");
    }
    if history["lastSuccessfulWarmupAt"].as_i64().is_some_and(|at| at > observed) {
        return Err("已有更新的预热请求");
    }
    Ok(trigger)
}

pub(super) fn log_list_check(core: &mut Core, id: &str, reason: &str, details: Value) {
    save_list_check(&mut core.store, id, reason, details);
}

fn save_list_check(store: &mut crate::store::Store, id: &str, reason: &str, details: Value) {
    const LOG: &str = "codexListResetChecks";
    let mut entries = store.get(LOG).as_array().cloned().unwrap_or_default();
    entries.push(json!({"at":now_ms(),"accountId":id,"reason":reason,"details":details}));
    if entries.len() > 100 { entries.drain(..entries.len() - 100); }
    if let Err(error) = store.set(LOG, Value::Array(entries)) {
        eprintln!("MeterNest: could not save list refresh diagnostic: {error}");
    }
}

fn list_reset(core: &mut Core, id: &str, quota: &Value) -> Option<String> {
    let now = now_ms();
    let history = record(core, "codex", id);
    let cached = codex_accounts::quota::prior_used_window(&core.store, id);
    let confirmed = confirmed_window(&history, now);
    let prior = cached.into_iter().chain(confirmed).max_by_key(|&(_, at)| at);
    let decision = if !scheduler_enabled(core, "codex") {
        Err("Codex 自动任务暂停")
    } else if !enabled(&preferences(core, id), "onReset") {
        Err("窗口到期预热已关闭")
    } else if quota["status"] != "ready" {
        Err("额度不可用")
    } else if native_id(core) == Some(id) && core.scheduler.busy.get("codex") == Some(&true) {
        Err("当前账号任务进行中")
    } else {
        early_reset_key(quota, prior, &history, now)
    };
    let window = window_of(quota).unwrap_or_default();
    let reason = decision.as_ref().err().copied().unwrap_or("检测到提前重置，进入补预热检查");
    log_list_check(core, id, reason, json!({
        "priorEnd":prior.map(|p| p.0), "observedAt":prior.map(|p| p.1),
        "fromWarmupLog":prior.is_some() && prior == confirmed,
        "startedAt":window["sample"]["startedAt"], "newEnd":window["end"],
        "used":window["used"], "weeklyUsed":weekly_window_of(quota).unwrap_or_default()["used"]
    }));
    decision.ok()
}

pub(super) fn tick_background(core: &mut Core, now: i64) {
    if let Some((at, id, list_request)) = candidates(core, now, false).into_iter().find(|(at, _, _)| *at <= now) {
        core.scheduler.background.requested_accounts.remove(&id);
        if list_request && core.scheduler.background.manual_order.front() == Some(&id) {
            core.scheduler.background.manual_order.pop_front();
            codex_accounts::subscription::refresh(core, Some(&id), "", true);
            core.scheduler.background.last_poll.insert(id.clone(), now);
            if native_id(core) == Some(&id) || core.scheduler.background.manual_native.as_ref() == Some(&id) {
                core.scheduler.background.running = Some(id.clone());
                crate::monitor::codex_quota::check(core, id.clone(), now, move |core, result| {
                    core.scheduler.background.running = None;
                    if native_id(core) != Some(&id) || !configured(core).contains_key(&id) {
                        log_list_check(core, &id, "当前账号已变更或未配置", Value::Null);
                    } else if let Ok(quota) = result {
                        if let Some(trigger) = list_reset(core, &id, &quota) {
                            perform(core, "codex", id, vec![trigger], false);
                        }
                    } else {
                        log_list_check(core, &id, "当前账号额度读取失败", Value::Null);
                    }
                    arm(core);
                });
            } else {
                start_background(core, id, ReadKind::ExplicitRefresh);
            }
            return;
        }
        if list_request {
            start_background(core, id, ReadKind::ListRefresh);
            return;
        }
        if native_id(core) == Some(&id) {
            core.scheduler.background.last_poll.insert(id.clone(), now);
            // Join the panel request if it started after this deadline.
            crate::monitor::codex_quota::check(core, id.clone(), at, move |core, result| {
                if core.scheduler.background.last_poll.get(&id) == Some(&now) {
                    let plan = result.as_ref().ok().and_then(|q| q["plan"].as_str()).unwrap_or("");
                    codex_accounts::subscription::refresh(core, Some(&id), plan, false);
                }
                arm(core);
            });
            return;
        }
        let config = preferences(core, &id);
        let task_due = active(&config) && {
            let history = record_const(core, "codex", &id);
            check_at(core, &id, &config, &history, now, next_task(&config, &history, now)) <= now
        };
        start_background(core, id, if task_due { ReadKind::Task } else { ReadKind::Poll });
    }
}

pub fn snapshot_for(core: &Core, id: &str) -> Value {
    if native_id(core) == Some(id) && core.scheduler.background.running.as_deref() != Some(id) {
        return super::snapshot(core)["codex"].clone();
    }
    let history = record(core, "codex", id);
    let background = &core.scheduler.background;
    let working = background.running.as_deref() == Some(id);
    let support = background.support.get(id).cloned().unwrap_or_default();
    let message = background.messages.get(id).cloned().unwrap_or_else(|| {
        if history["outcome"] == "error" || history["outcome"] == "uncertain" {
            safe_message(history["errorCode"].as_str().unwrap_or("ACTION_FAILED"))
        } else { String::new() }
    });
    json!({
        "checking": working && !background.sending,
        "running": working && background.sending,
        "paused": !scheduler_enabled(core, "codex"),
        "windowSupported": support["supported"],
        "windowDurationMinutes": support["durationMinutes"],
        "windowMessage": support["message"],
        "outcome": history["outcome"],
        "message": if history["outcome"] == "confirmed" { "预热成功" } else { &message },
        "previousWarmupCompletedAt": history["previousWarmupCompletedAt"],
        "warmupCompletedAt": history["warmupCompletedAt"],
        "pendingWindow": history["pendingWindow"],
        "nextQuotaRecoveryAt": history["nextQuotaRecoveryAt"],
    })
}

pub(super) fn publish_accounts(core: &Core, window: &crate::desktop::WebviewWindow) {
    if let Ok(catalog) = codex_accounts::saved_accounts(core.store.codex_accounts_path()) {
        for id in catalog.as_array().into_iter().flatten().filter_map(|row| row["id"].as_str()) {
            let _ = window.emit("meternest-account-automation-updated", &json!({"id":id, "state":snapshot_for(core, id)}));
        }
    }
}

pub fn run_for(core: &mut Core, id: String) -> Result<(), AppError> {
    if !scheduler_enabled(core, "codex") {
        return Err(action_error("SOURCE_HIDDEN"));
    }
    if native_busy(core) || core.scheduler.background.running.is_some() {
        return Err(AppError::message("Codex 正在执行任务，请稍后再试。"));
    }
    if native_id(core) == Some(&id) {
        scan_target(core, "codex", true, Some(id));
    } else {
        start_background(core, id, ReadKind::ManualTask);
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum ReadKind { Task, ManualTask, Poll, ListRefresh, ExplicitRefresh }

fn start_background(core: &mut Core, id: String, kind: ReadKind) {
    let manual = kind == ReadKind::ManualTask;
    let list = matches!(kind, ReadKind::ListRefresh | ReadKind::ExplicitRefresh);
    let poll_only = list || kind == ReadKind::Poll;
    core.scheduler.background.running = Some(id.clone());
    core.scheduler.background.sending = false;
    let now = now_ms();
    if !list {
        core.scheduler.background.last_poll.insert(id.clone(), now);
    }
    if !poll_only {
        core.scheduler.background.last_task_check.insert(id.clone(), now);
    }
    let path = core.store.codex_accounts_path();
    let proxy = core.proxy_url();
    let handle = core.handle.clone();
    if !poll_only { publish(core); }
    handle.clone().spawn_task(async move {
        let result: Result<_, AppError> = async {
            let mut profile = AutomationProfile::open(path, &id).await?;
            let quota = profile.quota(&proxy).await?;
            Ok((profile, quota))
        }.await;
        handle.post_job(Box::new(move |core| {
            if !list && !result.as_ref().is_ok_and(|(_, quota)| quota["status"] == "ready")
                && !core.scheduler.disposed && core.proxy_url() == proxy
            {
                codex_accounts::subscription::refresh(core, Some(&id), "", false);
            }
            if poll_only {
                let valid = !core.scheduler.disposed && scheduler_enabled(core, "codex")
                    && native_id(core) != Some(&id) && core.proxy_url() == proxy
                    && core.scheduler.background.last_poll.contains_key(&id);
                if kind == ReadKind::ExplicitRefresh {
                    if !valid {
                        log_list_check(core, &id, "账号或网络配置已变化", Value::Null);
                    } else if !result.as_ref().is_ok_and(|(_, quota)| quota["status"] == "ready") {
                        log_list_check(core, &id, "额度读取失败或不可用", Value::Null);
                    }
                }
                if valid {
                    if let Ok((profile, quota)) = result {
                        if quota["status"] == "ready" {
                            if list {
                                codex_accounts::quota::publish_full(core, &id, &quota, now_ms());
                                if kind == ReadKind::ExplicitRefresh {
                                    if let Some(trigger) = list_reset(core, &id, &quota) {
                                        after_quota(core, id, false, profile, quota, proxy, Some(trigger));
                                        return;
                                    }
                                }
                            } else {
                                codex_accounts::quota::remember_and_publish(core, &id, &quota, now_ms());
                            }
                        }
                    }
                }
                core.scheduler.background.running = None;
                arm(core);
                return;
            }
            match result {
                Ok((profile, quota)) => after_quota(core, id, manual, profile, quota, proxy, None),
                Err(error) => {
                    let diagnostic = error.quota_diagnostic.clone()
                        .unwrap_or_else(|| codex_accounts::quota::failure_result(&error));
                    quota_failed(core, &id, manual, error, diagnostic, now);
                }
            }
        }));
    });
}

const MAX_QUOTA_ATTEMPTS: u8 = 3;

fn read_attempts(history: &Value) -> HashMap<String, u8> {
    serde_json::from_value(history["backgroundAttempts"].clone()).unwrap_or_default()
}

fn note_quota_failure(attempts: &mut HashMap<String, u8>, due: &[String]) -> bool {
    attempts.retain(|key, _| due.contains(key));
    let mut exhausted = false;
    for key in due {
        let count = attempts.entry(key.clone()).or_default();
        if *count < MAX_QUOTA_ATTEMPTS {
            *count += 1;
            exhausted |= *count == MAX_QUOTA_ATTEMPTS;
        }
    }
    exhausted
}

fn quota_failed(core: &mut Core, id: &str, manual: bool, error: AppError, diagnostic: Value, started_at: i64) {
    let config = preferences(core, id);
    let mut history = record(core, "codex", id);
    let due = due_codex_keys_for(&config, true, &history, started_at);
    let check = if manual { "manual" } else if due.is_empty() { "poll" } else { "scheduled" };
    codex_accounts::quota::log_failure(&mut core.store, Some(id), check, diagnostic);
    let mut report = manual;
    if !manual && scheduler_enabled(core, "codex") && active(&config) && !due.is_empty() {
        let mut attempts = read_attempts(&history);
        report = note_quota_failure(&mut attempts, &due);
        // Keep the normal refresh interval between attempts at the same deadline.
        history["lastStartedAt"] = json!(started_at);
        history["backgroundAttempts"] = json!(attempts);
        if let Err(error) = save(core, "codex", id, history) {
            eprintln!("MeterNest: {error}");
            report = false;
        }
    }
    let result = report.then(|| ("error", quota_failure_message(&error.code, manual)));
    finish(core, id, manual, result, Some(error), now_ms());
}

fn after_quota(core: &mut Core, id: String, manual: bool, profile: AutomationProfile, quota: Value, proxy: String, early_reset: Option<String>) {
    let now = now_ms();
    if core.scheduler.disposed || !scheduler_enabled(core, "codex") || native_id(core) == Some(&id) {
        finish(core, &id, manual, None, None, now);
        return;
    }
    if !manual && (super::super::system_wake::waiting_for_scheduled_resume(core)
        || super::super::system_wake::settling_deadline(core, now).is_some()) {
        if early_reset.is_some() { log_list_check(core, &id, "系统唤醒等待中", Value::Null); }
        core.scheduler.background.last_task_check.remove(&id);
        finish(core, &id, manual, None, None, now);
        return;
    }
    let config = preferences(core, &id);
    let window = window_of(&quota);
    let weekly = weekly_window_of(&quota);
    if let Some(support) = window_support(&quota) {
        core.scheduler.background.support.insert(id.clone(), support);
    }
    if quota["status"] != "ready" {
        let code = if quota["status"] == "unavailable" { "CODEX_QUOTA_UNAVAILABLE" } else { "AUTH_REQUIRED" };
        quota_failed(core, &id, manual, action_error(code), codex_accounts::quota::unavailable_result(&quota), now);
        return;
    }
    if early_reset.is_none() {
        codex_accounts::quota::remember_and_publish(core, &id, &quota, now);
    }
    let mut history = record(core, "codex", &id);
    let previous_keys = history["keys"].clone();
    apply_observed_windows(&mut history, window.as_ref(), weekly.as_ref(), now, false);
    let supplemental = early_reset.is_some();
    let keys = if let Some(trigger) = early_reset {
        vec![trigger]
    } else if manual {
        manual_codex_keys(&history, window.as_ref(), weekly.as_ref(), now)
    } else {
        due_codex_keys_for(&config, window.is_some() || weekly.is_some(), &history, now)
    };
    if !manual && quota_trigger_time(&keys, now).is_some_and(|deadline| {
        quota["quotaSample"]["startedAt"].as_i64().is_none_or(|sample| sample < deadline)
    }) {
        // The polling read crossed the deadline. Verify the new window with a fresh read.
        core.scheduler.background.last_task_check.remove(&id);
        finish(core, &id, manual, None, None, now);
        return;
    }
    history["lastStartedAt"] = json!(now);
    let mut attempts = read_attempts(&history);
    if !manual {
        attempts.retain(|key, count| keys.contains(key) && *count >= MAX_QUOTA_ATTEMPTS);
        history["backgroundAttempts"] = json!(attempts);
        if history["outcome"] == "error" && attempts.is_empty() {
            core.scheduler.background.messages.remove(&id);
            history["outcome"] = json!(if history["warmupCompletedAt"].as_i64().unwrap_or(0) > 0 { "sent" } else { "idle" });
            history["errorCode"] = json!("");
        }
    }
    let keys: Vec<_> = keys.into_iter().filter(|key| {
        manual || attempts.get(key).copied().unwrap_or(0) < MAX_QUOTA_ATTEMPTS
    }).collect();
    let exhausted = [window.as_ref(), weekly.as_ref()].into_iter().flatten().any(|quota| {
        quota["end"].as_i64().is_some_and(|end| end > now)
            && quota["used"].as_f64().is_some_and(|used| used >= 100.0)
    });
    let already_done = completed_warmup_history(history.clone(), window.as_ref(), weekly.as_ref(), &keys, now).is_some();
    if keys.is_empty() || already_done || exhausted || !matches!(codex_warmup_decision(&quota, window.as_ref(), &keys, manual, now), Ok(CodexWarmupDecision::Send)) {
        if supplemental {
            let reason = if keys.is_empty() { "已达到重试上限" }
                else if already_done { "当前窗口已完成预热" }
                else if exhausted { "额度已用尽" }
                else { "发送条件未满足" };
            log_list_check(core, &id, reason, Value::Null);
        }
        // Keep an unready trigger available for the next fresh quota read.
        let history_pending = history["pendingWindow"] == true;
        if already_done { reserve_codex_keys(&mut history, &keys); }
        if let Err(error) = save(core, "codex", &id, history) {
            finish(core, &id, manual, Some(("error", safe_message(&error.code))), Some(error), now);
            return;
        }
        let outcome = manual.then(|| if already_done { ("skipped", "当前窗口已完成预热".into()) }
            else if exhausted { ("skipped", "额度已用尽，已跳过预热".into()) }
            else if history_pending { ("skipped", "窗口待确认，已跳过重复预热".into()) }
            else { ("skipped", CODEX_WARMUP_SKIPPED.into()) });
        finish(core, &id, manual, outcome, None, now);
        return;
    }
    reserve_codex_keys(&mut history, &keys);
    if let Err(error) = save(core, "codex", &id, history) {
        if supplemental { log_list_check(core, &id, "保存补预热计划失败", Value::Null); }
        finish(core, &id, manual, Some(("error", safe_message(&error.code))), Some(error), now);
        return;
    }
    if supplemental { log_list_check(core, &id, "开始补预热", Value::Null); }
    core.scheduler.background.sending = true;
    publish(core);
    let handle = core.handle.clone();
    handle.clone().spawn_task(async move {
        let mut profile = profile;
        let sent = crate::automations::codex_client::warmup_at(&id, Some(&proxy), Some(&profile)).await;
        let completed = now_ms();
        let after = if sent.is_ok() { profile.quota(&proxy).await.ok() } else { None };
        drop(profile);
        handle.post_job(Box::new(move |core| {
            if supplemental {
                let reason = if sent.is_ok() { "补预热请求完成" } else { "补预热请求失败或结果未确认" };
                log_list_check(core, &id, reason, json!({"completedAt":completed}));
            }
            match sent {
                Ok(outcome) => {
                    let sample = after.as_ref().and_then(window_of);
                    if let Some(quota) = after.filter(|quota| quota["status"] == "ready") {
                        codex_accounts::quota::remember_and_publish(core, &id, &quota, now_ms());
                    }
                    let mut history = record(core, "codex", &id);
                    log_warmup(&mut history, &outcome.model, completed, window.as_ref(), sample.as_ref());
                    let pending = (window.is_some() || sample.is_some()) && sample.as_ref().is_none_or(|w| provisional(w, completed) || w["end"].as_i64().unwrap_or(0) <= completed);
                    history["pendingWindow"] = json!(pending);
                    history["resetDue"] = json!(0);
                    if let Err(error) = save(core, "codex", &id, history) {
                        finish(core, &id, manual, Some(("error", safe_message(&error.code))), Some(error), completed);
                        return;
                    }
                    let result = if pending { ("sent", "预热请求已完成，窗口待确认") }
                        else if sample.is_none() { ("sent", "预热请求已完成") }
                        else { ("confirmed", "预热成功") };
                    finish(core, &id, manual, Some((result.0, result.1.into())), None, completed);
                    if pending { verify_later(core, id, completed); }
                }
                Err(error) => {
                    if error.code != "CODEX_UNCERTAIN" {
                        let mut history = record(core, "codex", &id);
                        history["keys"] = previous_keys;
                        if !manual {
                            let mut attempts = read_attempts(&history);
                            for key in keys {
                                attempts.insert(key, MAX_QUOTA_ATTEMPTS);
                            }
                            history["backgroundAttempts"] = json!(attempts);
                        }
                        let _ = save(core, "codex", &id, history);
                    }
                    let outcome = if error.code == "CODEX_UNCERTAIN" { "uncertain" } else { "error" };
                    finish(core, &id, manual, Some((outcome, safe_message(&error.code))), Some(error), now_ms());
                }
            }
        }));
    });
}

fn finish(core: &mut Core, id: &str, manual: bool, result: Option<(&str, String)>, error: Option<AppError>, at: i64) {
    if let Some((outcome, message)) = result {
        let mut history = record(core, "codex", id);
        if matches!(outcome, "sent" | "confirmed") {
            let next = history["nextQuotaRecoveryAt"].as_i64();
            rotate_warmup_times(&mut history, at, next);
            history["warmupAt"] = json!(at);
            history["lastSuccessfulWarmupAt"] = json!(at);
        }
        if outcome == "skipped" {
            history["skipReason"] = json!(message);
            history["skippedAt"] = json!(at);
        }
        history["outcome"] = json!(outcome);
        history["errorCode"] = json!(error.map(|error| normalize_code(&error.code)).unwrap_or_default());
        history["lastAt"] = json!(at);
        history["lastStartedAt"] = json!(at);
        history["trigger"] = json!(if manual { "manual" } else { "auto" });
        let message = match save(core, "codex", id, history) {
            Ok(()) => message,
            Err(error) => safe_message(&error.code),
        };
        core.scheduler.background.messages.insert(id.into(), message.clone());
        notify_warmup(core, id, manual, at, message);
    }
    core.scheduler.background.running = None;
    core.scheduler.background.sending = false;
    publish(core);
    arm(core);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_diagnostics_keep_only_the_latest_hundred_events() {
        let mut store = crate::store::Store::in_memory();
        for n in 0..102 {
            save_list_check(&mut store, "test", "当前窗口已有用量", json!({"sample":n}));
        }
        let entries = store.get("codexListResetChecks");
        assert_eq!(entries.as_array().unwrap().len(), 100);
        assert_eq!(entries[0]["details"]["sample"], 2);
        assert_eq!(entries[99]["accountId"], "test");
        assert_eq!(entries[99]["reason"], "当前窗口已有用量");
    }

    #[test]
    fn confirmed_zero_usage_history_recovers_a_missing_cache() {
        let now = 20_000_000;
        let completed = 15_000_000;
        let end = completed + FIVE_HOURS_MS;
        let mut history = json!({"lastSuccessfulWarmupAt":completed,"warmupLog":[{
            "confirmed":true,"completedAt":completed,"after":{"end":end+1000},
            "verification":{"used":0.0,"end":end}
        }]});
        let quota = json!({"status":"ready","quotaSample":{"startedAt":now-3000},
            "buckets":[{"primary":{"windowDurationMins":300,"remainingPercent":100,"resetsAt":38000}}]});
        let prior = confirmed_window(&history, now);
        assert_eq!(prior, Some((end, completed)));
        let key = early_reset_key(&quota, prior, &history, now).unwrap();
        reserve_codex_keys(&mut history, &[key]);
        assert_eq!(early_reset_key(&quota, prior, &history, now), Err("该窗口已安排补预热"));
        assert_eq!(confirmed_window(&history, end), None);
        history["warmupLog"][0]["verification"] = Value::Null;
        assert_eq!(confirmed_window(&history, now), Some((end+1000, completed)));
        history["warmupLog"][0]["confirmed"] = json!(false);
        assert_eq!(confirmed_window(&history, now), None);
    }

    #[test]
    fn replay_full_windows_before_manual_retry() {
        // Milliseconds since midnight. Replay the two observed pending reads.
        for (completed, end, started, fresh_end) in [
            (30_584_655_i64, 48_584_000_i64, 35_868_844_i64, 53_871_i64),
            (30_598_166, 48_598_000, 35_825_262, 53_827),
        ] {
            let history = json!({"lastSuccessfulWarmupAt":completed,"warmupLog":[{
                "completedAt":completed,"confirmed":true,"verification":{"end":end,"used":0.0}
            }]});
            let quota = json!({"status":"ready","quotaSample":{"startedAt":started},
                "buckets":[{"primary":{"windowDurationMins":300,"remainingPercent":100,"resetsAt":fresh_end}}]});
            let now = started + 3500;
            let prior = confirmed_window(&history, now);
            assert_eq!(early_reset_key(&quota, prior, &history, now), Ok(format!("early-reset:{end}")));
        }
    }

    #[test]
    fn early_reset_requires_a_used_unexpired_window_and_new_idle_quota() {
        let now = 20_000_000;
        let old = Some((now + 3600000, now - 60000));
        let mut quota = json!({"status":"ready","quotaSample":{"startedAt":now},"buckets":[{
            "primary":{"windowDurationMins":300,"remainingPercent":100,"resetsAt":38000},
            "secondary":{"windowDurationMins":10080,"remainingPercent":60,"resetsAt":80000}
        }]});
        let sent = json!({"lastSuccessfulWarmupAt":now-1000});
        assert!(early_reset_key(&quota, old, &sent, now).is_err());
        let mut history = json!({});
        let key = early_reset_key(&quota, old, &history, now).unwrap();
        reserve_codex_keys(&mut history, &[key]);
        assert!(early_reset_key(&quota, old, &history, now).is_err());
        assert!(early_reset_key(&quota, None, &Value::Null, now).is_err());
        assert!(early_reset_key(&quota, Some((now, now-60000)), &Value::Null, now).is_err());
        quota["buckets"][0]["secondary"]["remainingPercent"] = json!(0);
        assert!(early_reset_key(&quota, old, &Value::Null, now).is_err());
        quota["buckets"][0]["secondary"]["remainingPercent"] = json!(60);
        quota["buckets"][0]["primary"]["remainingPercent"] = json!(99);
        assert!(early_reset_key(&quota, old, &Value::Null, now).is_err());
        quota["buckets"][0]["primary"]["remainingPercent"] = json!(100);
        quota["buckets"][0]["primary"]["resetsAt"] = json!(23600);
        assert!(early_reset_key(&quota, old, &Value::Null, now).is_err());
    }

    #[test]
    fn new_account_keeps_inactive_daily_times() {
        let cfg = new_account_defaults();
        let validated = crate::prefs::validate_automation(json!({"codex":cfg,"workbuddy":{"daily":false}})).unwrap();
        assert_eq!(validated["codex"], cfg);
        assert!(enabled(&cfg, "notify") && enabled(&cfg, "wake") && enabled(&cfg, "onReset"));
        assert!(!enabled(&cfg, "daily"));
        assert_eq!(cfg["times"], json!(["06:00","11:02","16:05","21:06"]));
        assert_eq!(next_task(&cfg, &json!({}), 1), None);
    }

    #[test]
    fn list_checks_startup_each_reset_renewal_and_half_hour_fallback() {
        let row = json!({"subscriptionUntil":800_000,"quota":{"windows":[
            {"windowDurationMins":10080,"resetsAt":700},
            {"windowDurationMins":300,"resetsAt":300.0},
            {"windowDurationMins":60,"resetsAt":200}
        ]}});
        assert_eq!(list_deadline(&row, None, 100, 30 * 60_000), 100);
        assert_eq!(list_deadline(&row, Some(100), 200, 60_000), 60_100);
        assert_eq!(list_deadline(&row, Some(100), 200, 600_000), 300_000);
        assert_eq!(list_deadline(&row, Some(100), 200, 30 * 60_000), 300_000);
        assert_eq!(list_deadline(&row, Some(300_000), 710_000, 30 * 60_000), 700_000);
        assert_eq!(list_deadline(&row, Some(710_000), 710_000, 30 * 60_000), 800_000);
        assert_eq!(list_deadline(&row, Some(800_000), 810_000, 30 * 60_000), 2_600_000);
        assert_eq!(list_deadline(&json!({"subscriptionUntil":9000000}), Some(10), 20, 30 * 60_000), 1_800_010);
    }

    #[test]
    fn simultaneous_deadlines_are_consumed_once_and_do_not_wake() {
        let row = json!({"subscriptionUntil":300000,"quota":{"windows":[
            {"windowDurationMins":300,"resetsAt":300},
            {"windowDurationMins":10080,"resetsAt":300}
        ]}});
        let poll = list_deadline(&row, Some(1), 299999, 30 * 60_000);
        assert_eq!(poll, 300000);
        assert_eq!(next_background_check(None, poll, 0, true, true), None);
        assert_eq!(next_background_check(None, poll, 310000, true, false), Some(310000));
        assert_eq!(list_deadline(&row, Some(310000), 310001, 30 * 60_000), 2110000);
    }

    #[test]
    fn ordinary_refresh_is_independent_of_automation_and_never_wakes() {
        let next = |task, last, online, wake| next_background_check(task, list_deadline(&Value::Null, last, 1000, 30 * 60_000), 0, online, wake);
        assert_eq!(next(None, None, true, false), Some(1000));
        assert_eq!(next(None, Some(500), true, false), Some(1_800_500));
        assert_eq!(next(None, None, true, true), None);
        assert_eq!(next(None, None, false, false), None);
        assert_eq!(next(Some(2000), Some(500), true, false), Some(2000));
        assert_eq!(next(Some(2000), None, true, true), Some(2000));
    }

    #[test]
    fn manual_refresh_queues_only_idle_saved_accounts_without_moving_deadlines() {
        let mut background = Background::default();
        background.running = Some("a".into());
        background.last_poll.insert("a".into(), 100);
        background.last_poll.insert("b".into(), 200);
        let rows = json!([{"id":"a"},{"id":"b"},{"id":"c"},{"id":"d","needsLogin":true}]);
        let queue = refresh_order(&rows, &["c".into(),"b".into()], background.running.as_deref());
        assert_eq!(queue, ["c","b"]);
        assert_eq!(background.last_poll.get("a"), Some(&100));
        assert_eq!(background.last_poll.get("b"), Some(&200));
    }

    #[test]
    fn manual_refresh_keeps_native_in_place_and_appends_new_accounts() {
        let rows = json!([{"id":"new"},{"id":"mine","active":true},{"id":"first"},{"id":"last"},{"id":"expired","needsLogin":true}]);
        let order = ["first", "expired", "mine", "last"].map(str::to_owned);
        assert_eq!(refresh_order(&rows, &order, None), ["first","mine","last","new"]);
    }

    #[test]
    fn simultaneous_warmups_follow_the_saved_account_order() {
        let mut rows = vec![
            (100, "b".into(), false),
            (50, "z".into(), false),
            (100, "a".into(), false),
            (100, "c".into(), false),
        ];
        sort_candidates(&mut rows, &["c".into(), "a".into(), "b".into()]);
        let ids: Vec<_> = rows.into_iter().map(|(_, id, _)| id).collect();
        assert_eq!(ids, ["z", "c", "a", "b"]);
    }

    #[test]
    fn polling_is_silent_and_each_due_task_reports_once_after_retries() {
        let mut attempts = HashMap::new();
        assert!(!note_quota_failure(&mut attempts, &[]));
        let due = ["weekly:first".into()];
        assert!(!note_quota_failure(&mut attempts, &due));
        assert!(!note_quota_failure(&mut attempts, &due));
        assert!(note_quota_failure(&mut attempts, &due));
        assert!(!note_quota_failure(&mut attempts, &due));
        let next = ["weekly:next".into()];
        assert!(!note_quota_failure(&mut attempts, &next));
        assert!(!attempts.contains_key(&due[0]));
    }

    #[test]
    fn legacy_preferences_follow_the_first_verified_native_account_once() {
        let legacy = json!({"onReset":true,"daily":true,"times":["09:30"],"notify":true,"wake":true});
        let mut prefs = json!({"automation":{"codex":legacy,"workbuddy":{"daily":true}}});
        let mut entries = Map::new();
        assert!(migrate_preferences(&mut prefs, &mut entries, "personal"));
        assert!(!migrate_preferences(&mut prefs, &mut entries, "team"));
        assert_eq!(entries["personal"], legacy);
        assert!(entries.get("team").is_none());
        assert_eq!(prefs["automation"]["workbuddy"]["daily"], true);
    }

    #[test]
    fn distinct_accounts_keep_separate_window_deadlines_and_processed_keys() {
        let config = json!({"daily":false,"onReset":true});
        let now = 1_800_000_000_000_i64;
        let personal = json!({"windowEnd":now-1000,"weeklyWindowEnd":now+60_000,"keys":[format!("reset:{}",now-1000)]});
        let team = json!({"windowEnd":now+4000,"weeklyWindowEnd":now-1000,"keys":[]});
        assert_eq!(next_task(&config, &personal, now), Some(now+60_000));
        assert_eq!(next_task(&config, &team, now), Some(now+4000+RESET_DELAY));
        assert!(due_codex_keys_for(&config, true, &personal, now).is_empty());
        assert_eq!(due_codex_keys_for(&config, true, &team, now), vec![format!("weekly:{}",now-1000)]);
    }
}
